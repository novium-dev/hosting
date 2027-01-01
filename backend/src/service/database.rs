use super::*;
use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, DatabasePermissions};
use crate::db::database::instance::{self, NewInstance};
use crate::db::database::{MAX_PROJECT_INSTANCES, ProjectInstance, backup_job};
use crate::db::project::{self, ProjectId};
use crate::service::database::database_service_error::{
    CreateInstanceDatabaseError, CreateInstanceUserError, CreateProjectInstanceError,
    DeleteInstanceDatabaseError, DeleteInstanceUserError, DeleteProjectInstanceError,
    ExportInstanceDatabaseError, ListInstanceDatabasesError, ListInstanceUsersError,
    ListProjectInstancesError, PowerProjectInstanceError, RotateInstanceUserPasswordError,
    SetInstanceUserGrantsError,
};
use crate::service::database_backup::{attachment, dump_extension, require_backups};
use crate::service::error_database_agent_error::FromDatabaseAgentError;
use crate::service::error_database_instance_not_found::FromDatabaseInstanceNotFound;
use crate::service::error_database_limit_exceeded::FromDatabaseLimitExceeded;
use crate::service::error_database_not_found::FromDatabaseNotFound;
use crate::service::error_database_type_unavailable::FromDatabaseTypeUnavailable;
use crate::service::error_project_not_found::FromProjectNotFound;
use crate::utils::name::display_name;
use crate::utils::task::detached_transaction;
use database_agent_common::identifier::{LABEL_MAX_LENGTH, LABEL_MIN_LENGTH};
use database_agent_common::service::FileResponse;
use database_agent_common::service::database::DatabaseService as _;
use database_agent_common::service::instance::InstanceService as _;
use database_agent_common::service::instance::instance_service_error::ExportInstanceError as AgentExportError;
use database_agent_common::service::user::UserService as _;
use database_agent_common::types::{
    ApiInstance, ContainerState, DatabaseType, PowerAction, ResourceUsage, StoredDatabase,
    StoredUser, UserGrant, validate_database_name,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::debug;
use uuid::Uuid;
use zelus::service;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ProjectInstanceInfo {
    pub(crate) id: Uuid,
    #[serde(rename = "type")]
    pub(crate) kind: DatabaseType,
    pub(crate) display: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) state: ContainerState,
    pub(crate) utilization: Option<ResourceUsage>,
    pub(crate) memory_limit: Option<i64>,
    pub(crate) disk_limit: Option<i64>,
    pub(crate) suspended: bool,
    pub(crate) created: chrono::DateTime<chrono::Utc>,
}

impl ProjectInstanceInfo {
    fn new(instance: ProjectInstance, state: ContainerState, remote: Option<&ApiInstance>) -> Self {
        Self {
            id: instance.id,
            kind: instance.kind,
            host: instance.host.public_host.clone(),
            port: instance.host.port(instance.kind),
            display: instance.display,
            state,
            utilization: remote.map(|remote| remote.utilization),
            memory_limit: remote.map(|remote| remote.data.memory),
            disk_limit: remote.map(|remote| remote.data.disk),
            suspended: remote.is_some_and(|remote| remote.data.suspended),
            created: instance.created,
        }
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateProjectInstance {
    pub(crate) display: String,
    #[serde(rename = "type")]
    pub(crate) kind: DatabaseType,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct InstanceDatabaseInfo {
    #[serde(flatten)]
    pub(crate) database: StoredDatabase,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct InstanceUserInfo {
    #[serde(flatten)]
    pub(crate) user: StoredUser,
    /// The name the client connects with, which carries the user's short uuid.
    pub(crate) identifier: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) uri: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateInstanceDatabase {
    pub(crate) name: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateInstanceUser {
    pub(crate) username: String,
    /// The databases the user is granted on, each with its access level.
    #[serde(default)]
    pub(crate) grants: Vec<UserGrant>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct SetInstanceUserGrants {
    /// Replaces the user's grants; a database left out means no access.
    #[serde(default)]
    pub(crate) grants: Vec<UserGrant>,
}

pub(crate) fn agent_failure<E: FromDatabaseAgentError>(error: impl core::fmt::Debug) -> E {
    tracing::error!("The database agent returned an error: {error:?}");
    <E as FromDatabaseAgentError>::from()
}

pub(crate) fn validate_username(username: &str) -> bool {
    (LABEL_MIN_LENGTH..=LABEL_MAX_LENGTH).contains(&username.len())
        && username.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn default_database<'a>(user: &StoredUser, databases: &'a [StoredDatabase]) -> Option<&'a str> {
    let mut grants = user.grants.clone();
    grants.sort_by_key(|grant| !grant.access.is_write());

    grants.iter().find_map(|grant| {
        databases
            .iter()
            .find(|database| database.uuid == grant.database_uuid)
            .map(|database| database.name.as_str())
    })
}

impl ProjectInstance {
    async fn user_info<E: FromDatabaseAgentError>(
        &self,
        user: StoredUser,
    ) -> Result<InstanceUserInfo, E> {
        if !self.kind.has_named_databases() {
            return Ok(connection_info(self, user, ""));
        }

        let databases = self
            .host
            .sdk
            .list_databases(self.id)
            .await
            .map_err(agent_failure::<E>)?;
        let path = default_database(&user, &databases).unwrap_or_default();
        Ok(connection_info(self, user, path))
    }

    pub(crate) async fn named_database<E: FromDatabaseNotFound>(
        &self,
        database: Uuid,
    ) -> Result<StoredDatabase, E> {
        self.host
            .sdk
            .get_database(self.id, database)
            .await
            .map_err(|err| {
                debug!("Unable to read the database {database}: {err:?}");
                <E as FromDatabaseNotFound>::from()
            })
    }
}

pub(crate) fn connection_info(
    instance: &ProjectInstance,
    user: StoredUser,
    path: &str,
) -> InstanceUserInfo {
    let identifier = user.identifier();
    let host = instance.host.public_host.clone();
    let port = instance.host.port(instance.kind);

    InstanceUserInfo {
        uri: format!(
            "{}://{identifier}:{}@{host}:{port}/{path}",
            instance.kind.uri_scheme(),
            user.password
        ),
        identifier,
        host,
        port,
        user,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Provision {
    Fresh { bypass_limit: bool },
    Reuse,
}

enum ProvisionedSlot {
    Existing(Uuid),
    Created(Box<ApiInstance>),
}

impl Backend {
    pub(crate) async fn provision_instance<E>(
        &self,
        project_id: ProjectId,
        kind: DatabaseType,
        display: String,
        mode: Provision,
    ) -> Result<(ProjectInstance, Option<ApiInstance>), E>
    where
        E: From<sqlx::Error>
            + FromProjectNotFound
            + FromDatabaseLimitExceeded
            + FromDatabaseTypeUnavailable
            + FromDatabaseAgentError
            + Send
            + 'static,
    {
        let defaults = self
            .config
            .databases
            .defaults_for(kind)
            .ok_or_else(<E as FromDatabaseTypeUnavailable>::from)?;

        debug!(
            "Provisioning a {kind} instance for project {project_id} with defaults: {defaults:?}"
        );

        let create = defaults.to_create(kind);
        let host = self
            .pick_database_host::<E>(project_id)
            .await?
            .ok_or_else(<E as FromDatabaseTypeUnavailable>::from)?;

        let agent = Arc::clone(&host);
        let stored_display = display.clone();
        let created = chrono::Utc::now();
        let slot = detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                if !project::lock(&mut **tx, project_id).await? {
                    return Err(<E as FromProjectNotFound>::from());
                }

                match mode {
                    Provision::Reuse => {
                        if let Some(id) =
                            instance::oldest_of_kind(&mut **tx, project_id, kind).await?
                        {
                            return Ok(ProvisionedSlot::Existing(id));
                        }
                    }
                    Provision::Fresh { bypass_limit } => {
                        let count = instance::count_for_project(&mut **tx, project_id).await?;
                        if count >= MAX_PROJECT_INSTANCES && !bypass_limit {
                            return Err(<E as FromDatabaseLimitExceeded>::from());
                        }
                    }
                }

                let remote = agent
                    .sdk
                    .create_instance(create)
                    .await
                    .map_err(agent_failure::<E>)?;

                let stored = NewInstance {
                    id: remote.data.uuid,
                    host: agent.id,
                    project: project_id,
                    kind,
                    display: &stored_display,
                    created,
                }
                .insert(&mut **tx)
                .await;

                if let Err(err) = stored {
                    if let Err(cleanup) = agent.sdk.delete_instance(remote.data.uuid).await {
                        tracing::error!(
                            "Failed to roll back the remote instance {}: {cleanup:?}",
                            remote.data.uuid
                        );
                    }
                    return Err(err.into());
                }

                Ok(ProvisionedSlot::Created(Box::new(remote)))
            })
        })
        .await?;

        match slot {
            ProvisionedSlot::Existing(id) => Ok((
                self.project_instances::<E>(project_id, Some(id))
                    .await?
                    .pop()
                    .ok_or_else(<E as FromDatabaseTypeUnavailable>::from)?,
                None,
            )),
            ProvisionedSlot::Created(remote) => {
                if let Err(err) = host
                    .sdk
                    .power_instance(remote.data.uuid, PowerAction::Start)
                    .await
                {
                    tracing::warn!(
                        "Failed to start the new instance {}: {err:?}",
                        remote.data.uuid
                    );
                }

                Ok((
                    ProjectInstance {
                        id: remote.data.uuid,
                        kind,
                        display,
                        created,
                        backup_limit: None,
                        host,
                    },
                    Some(*remote),
                ))
            }
        }
    }

    pub(crate) async fn remove_instance<E>(&self, instance: ProjectInstance) -> Result<(), E>
    where
        E: From<sqlx::Error> + FromDatabaseAgentError + Send + 'static,
    {
        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                instance::delete(&mut **tx, instance.id, None).await?;

                instance
                    .host
                    .sdk
                    .delete_instance(instance.id)
                    .await
                    .map_err(agent_failure::<E>)?;

                Ok(())
            })
        })
        .await
    }

    pub(crate) async fn require_instance<E>(
        &self,
        project: ProjectId,
        instance: Uuid,
    ) -> Result<ProjectInstance, E>
    where
        E: From<sqlx::Error> + FromDatabaseInstanceNotFound,
    {
        self.project_instances::<E>(project, Some(instance))
            .await?
            .pop()
            .ok_or_else(<E as FromDatabaseInstanceNotFound>::from)
    }
}

#[service(path = "/project/{project_id}/instances", tag = "database", no_sdk)]
pub(crate) impl DatabaseService for Backend {
    /// Lists the project's database instances with their live state.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::VIEW`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, project::not_found, db::failure <- [sql:*])]
    async fn list_project_instances(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<Vec<ProjectInstanceInfo>, _> {
        auth.require::<_, _, ListProjectInstancesError>(project_id, DatabasePermissions::VIEW)?;

        let instances = self
            .project_instances::<ListProjectInstancesError>(project_id, None)
            .await?;

        let mut infos = Vec::with_capacity(instances.len());
        for instance in instances {
            let remote = instance.host.sdk.get_instance(instance.id).await.ok();
            let state = remote
                .as_ref()
                .map_or(ContainerState::Offline, |remote| remote.utilization.state);
            infos.push(ProjectInstanceInfo::new(instance, state, remote.as_ref()));
        }

        Ok(infos)
    }

    /// Creates a database instance for the project.
    ///
    /// The project picks only the engine; its image and limits come from the
    /// instance defaults in the backend config. A project may own up to four
    /// instances, or more with [`AdminPermissions::LIMITS_BYPASS`].
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::MANAGE`].
    #[route("", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{limit_exceeded, type_unavailable, agent_error}, input::name_invalid,
        db::failure <- [sql:*])]
    async fn create_project_instance(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        payload: CreateProjectInstance,
    ) -> Result<ProjectInstanceInfo, _> {
        auth.require::<_, _, CreateProjectInstanceError>(project_id, DatabasePermissions::MANAGE)?;

        let display =
            display_name(&payload.display).ok_or(CreateProjectInstanceError::InputNameInvalid)?;

        let may_bypass = auth
            .require::<_, _, CreateProjectInstanceError>((), AdminPermissions::LIMITS_BYPASS)
            .is_ok();

        let (instance, remote) = self
            .provision_instance::<CreateProjectInstanceError>(
                project_id,
                payload.kind,
                display,
                Provision::Fresh {
                    bypass_limit: may_bypass,
                },
            )
            .await?;

        let mut info =
            ProjectInstanceInfo::new(instance, ContainerState::Starting, remote.as_ref());
        info.utilization = None;
        Ok(info)
    }

    /// Deletes an instance together with everything stored in it.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::MANAGE`].
    #[route("/{instance_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn delete_project_instance(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteProjectInstanceError>(project_id, DatabasePermissions::MANAGE)?;

        let instance = self
            .require_instance::<DeleteProjectInstanceError>(project_id, instance_id)
            .await?;

        self.remove_instance::<DeleteProjectInstanceError>(instance)
            .await
    }

    /// Starts, stops, restarts or kills an instance.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::POWER`].
    #[route("/{instance_id}/power", method = POST)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn power_project_instance(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        action: PowerAction,
    ) -> Result<(), _> {
        auth.require::<_, _, PowerProjectInstanceError>(project_id, DatabasePermissions::POWER)?;

        let instance = self
            .require_instance::<PowerProjectInstanceError>(project_id, instance_id)
            .await?;

        instance
            .host
            .sdk
            .power_instance(instance.id, action)
            .await
            .map_err(agent_failure::<PowerProjectInstanceError>)
    }

    /// Lists the databases on one of the project's instances.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::VIEW`].
    #[route("/{instance_id}/databases", method = GET)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn list_instance_databases(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
    ) -> Result<Vec<InstanceDatabaseInfo>, _> {
        auth.require::<_, _, ListInstanceDatabasesError>(project_id, DatabasePermissions::VIEW)?;

        let instance = self
            .require_instance::<ListInstanceDatabasesError>(project_id, instance_id)
            .await?;

        Ok(instance
            .host
            .sdk
            .list_databases(instance.id)
            .await
            .map_err(agent_failure::<ListInstanceDatabasesError>)?
            .into_iter()
            .map(|database| InstanceDatabaseInfo { database })
            .collect())
    }

    /// Creates a database on one of the project's instances. There is no limit
    /// on how many an instance may hold.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::MANAGE`].
    #[route("/{instance_id}/databases", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, name_invalid, agent_error}, db::failure <- [sql:*])]
    async fn create_instance_database(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        payload: CreateInstanceDatabase,
    ) -> Result<InstanceDatabaseInfo, _> {
        auth.require::<_, _, CreateInstanceDatabaseError>(project_id, DatabasePermissions::MANAGE)?;

        let instance = self
            .require_instance::<CreateInstanceDatabaseError>(project_id, instance_id)
            .await?;

        if !validate_database_name(instance.kind, &payload.name) {
            return Err(CreateInstanceDatabaseError::DatabaseNameInvalid);
        }

        let database = instance
            .host
            .sdk
            .create_database(instance.id, payload.name)
            .await
            .map_err(agent_failure::<CreateInstanceDatabaseError>)?;

        Ok(InstanceDatabaseInfo { database })
    }

    /// Deletes a database together with every user granted on it. For engines
    /// without named databases (Redis), `database_id` is the instance's id and
    /// the whole instance is deleted.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::MANAGE`].
    #[route("/{instance_id}/databases/{database_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn delete_instance_database(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        database_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteInstanceDatabaseError>(project_id, DatabasePermissions::MANAGE)?;

        let instance = self
            .require_instance::<DeleteInstanceDatabaseError>(project_id, instance_id)
            .await?;

        if instance.kind.has_named_databases() {
            instance
                .host
                .sdk
                .delete_database(instance.id, database_id)
                .await
                .map_err(agent_failure::<DeleteInstanceDatabaseError>)?;
            backup_job::delete(&*self.database, instance.id, database_id).await?;
            return Ok(());
        }

        if database_id != instance.id {
            return Err(DeleteInstanceDatabaseError::DatabaseInstanceNotFound);
        }

        self.remove_instance::<DeleteInstanceDatabaseError>(instance)
            .await
    }

    /// Downloads a dump of a database without storing it as a backup.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::EXPORT`].
    #[route("/{instance_id}/databases/{database_id}/export", method = GET, raw)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, not_found, offline, backup_unsupported, agent_error},
        db::failure <- [sql:*])]
    async fn export_instance_database(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        database_id: Uuid,
    ) -> Result<FileResponse, _> {
        auth.require::<_, _, ExportInstanceDatabaseError>(project_id, DatabasePermissions::EXPORT)?;

        let instance = self
            .require_instance::<ExportInstanceDatabaseError>(project_id, instance_id)
            .await?;
        require_backups::<ExportInstanceDatabaseError>(&instance)?;

        let database = instance
            .named_database::<ExportInstanceDatabaseError>(database_id)
            .await?;

        let response = instance
            .host
            .sdk
            .export_instance(instance.id, Some(database.name.clone()))
            .await
            .map_err(|err| match err {
                AgentExportError::InstanceNotFound => {
                    ExportInstanceDatabaseError::DatabaseInstanceNotFound
                }
                AgentExportError::InstanceOffline => ExportInstanceDatabaseError::DatabaseOffline,
                other => agent_failure(other),
            })?;

        let FileResponse::Header { stream, .. } = response else {
            return Err(agent_failure("the agent sent an unexpected response"));
        };

        let file_name = format!(
            "{}-{}.{}",
            database.name,
            chrono::Utc::now().format("%Y%m%d-%H%M%S"),
            dump_extension(instance.kind)
        );

        Ok(FileResponse::Header {
            stream,
            disposition: attachment(&file_name),
            r#type: None,
        })
    }

    /// Lists the users on one of the project's instances, with the connection
    /// string each of them uses.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::VIEW`].
    #[route("/{instance_id}/users", method = GET)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn list_instance_users(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
    ) -> Result<Vec<InstanceUserInfo>, _> {
        auth.require::<_, _, ListInstanceUsersError>(project_id, DatabasePermissions::VIEW)?;

        let instance = self
            .require_instance::<ListInstanceUsersError>(project_id, instance_id)
            .await?;

        let databases = if instance.kind.has_named_databases() {
            instance
                .host
                .sdk
                .list_databases(instance.id)
                .await
                .map_err(agent_failure::<ListInstanceUsersError>)?
        } else {
            Vec::new()
        };

        Ok(instance
            .host
            .sdk
            .list_users(instance.id)
            .await
            .map_err(agent_failure::<ListInstanceUsersError>)?
            .into_iter()
            .map(|user| {
                let path = default_database(&user, &databases).unwrap_or_default();
                connection_info(&instance, user, path)
            })
            .collect())
    }

    /// Creates a user, granted on as many of the instance's databases as the
    /// payload lists, each read-only or read-write.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::USERS_MANAGE`].
    #[route("/{instance_id}/users", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, name_invalid, agent_error}, db::failure <- [sql:*])]
    async fn create_instance_user(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        payload: CreateInstanceUser,
    ) -> Result<InstanceUserInfo, _> {
        auth.require::<_, _, CreateInstanceUserError>(
            project_id,
            DatabasePermissions::USERS_MANAGE,
        )?;

        if !validate_username(&payload.username) {
            return Err(CreateInstanceUserError::DatabaseNameInvalid);
        }

        let instance = self
            .require_instance::<CreateInstanceUserError>(project_id, instance_id)
            .await?;

        let user = instance
            .host
            .sdk
            .create_user(instance.id, payload.username, payload.grants)
            .await
            .map_err(agent_failure::<CreateInstanceUserError>)?;

        instance.user_info::<CreateInstanceUserError>(user).await
    }

    /// Replaces a user's database grants. Databases left out of the payload
    /// lose their access.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::USERS_MANAGE`].
    #[route("/{instance_id}/users/{user_id}/grants", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, user_not_found, agent_error}, db::failure <- [sql:*])]
    async fn set_instance_user_grants(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        user_id: Uuid,
        payload: SetInstanceUserGrants,
    ) -> Result<InstanceUserInfo, _> {
        auth.require::<_, _, SetInstanceUserGrantsError>(
            project_id,
            DatabasePermissions::USERS_MANAGE,
        )?;

        let instance = self
            .require_instance::<SetInstanceUserGrantsError>(project_id, instance_id)
            .await?;

        let user = instance
            .host
            .sdk
            .set_user_grants(instance.id, user_id, payload.grants)
            .await
            .map_err(agent_failure::<SetInstanceUserGrantsError>)?;

        instance.user_info::<SetInstanceUserGrantsError>(user).await
    }

    /// Deletes a user.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::USERS_MANAGE`].
    #[route("/{instance_id}/users/{user_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn delete_instance_user(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        user_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteInstanceUserError>(
            project_id,
            DatabasePermissions::USERS_MANAGE,
        )?;

        let instance = self
            .require_instance::<DeleteInstanceUserError>(project_id, instance_id)
            .await?;

        instance
            .host
            .sdk
            .delete_user(instance.id, user_id)
            .await
            .map_err(agent_failure::<DeleteInstanceUserError>)
    }

    /// Replaces a user's password with a freshly generated one.
    ///
    /// # Permissions
    /// Requires [`DatabasePermissions::USERS_MANAGE`].
    #[route("/{instance_id}/users/{user_id}/rotate", method = POST)]
    #[error(auth::{permission_denied, unreachable}, project::not_found,
        database::{instance_not_found, agent_error}, db::failure <- [sql:*])]
    async fn rotate_instance_user_password(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        instance_id: Uuid,
        user_id: Uuid,
    ) -> Result<InstanceUserInfo, _> {
        auth.require::<_, _, RotateInstanceUserPasswordError>(
            project_id,
            DatabasePermissions::USERS_MANAGE,
        )?;

        let instance = self
            .require_instance::<RotateInstanceUserPasswordError>(project_id, instance_id)
            .await?;

        instance
            .host
            .sdk
            .rotate_user_password(instance.id, user_id)
            .await
            .map_err(agent_failure::<RotateInstanceUserPasswordError>)?;

        let user = instance
            .host
            .sdk
            .get_user(instance.id, user_id)
            .await
            .map_err(agent_failure::<RotateInstanceUserPasswordError>)?;

        instance
            .user_info::<RotateInstanceUserPasswordError>(user)
            .await
    }
}
