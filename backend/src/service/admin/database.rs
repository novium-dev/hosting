use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::AdminPermissions;
use crate::cluster::SyncTarget;
use crate::db::Change;
use crate::db::database::host::{self, HostChanges};
use crate::db::database::instance::{self, InstanceChanges};
use crate::db::group::{GroupRef, all_groups_exist, group_labels, group_refs};
use crate::db::project::ProjectId;
use crate::registration::{DatabaseHostRegistration, Pending};
use crate::service::admin::database::database_admin_service_error::{
    CreateDatabaseHostError, DeleteDatabaseHostError, DeleteDatabaseInstanceError,
    ExtendDatabaseHostRegistrationError, ListDatabaseHostRegistrationsError,
    ListDatabaseHostsError, ListDatabaseInstancesError, UpdateDatabaseHostError,
    UpdateDatabaseHostRegistrationError, UpdateDatabaseInstanceError,
};
use crate::service::database::agent_failure;
use crate::service::*;
use crate::utils::name::display_name;
use crate::utils::task::detached_transaction;
use core::str::FromStr as _;
use database_agent_common::service::instance::InstanceService as _;
use database_agent_common::types::{
    ApiInstance, DatabaseType, SetupAgentConfig, StoredInstanceUpdate,
};
use serde::{Deserialize, Serialize};
use sqlx::Connection as _;
use std::collections::HashMap;
use url::Url;
use uuid::Uuid;
use zelus::service;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct DatabaseHostInfo {
    pub(crate) id: Uuid,
    pub(crate) display: String,
    pub(crate) groups: Vec<GroupRef>,
    pub(crate) url: String,
    pub(crate) public_host: String,
    pub(crate) maintenance: bool,
    pub(crate) ports: HashMap<DatabaseType, u16>,
    pub(crate) instance_count: i64,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateDatabaseHost {
    pub(crate) display: String,
    #[serde(default)]
    pub(crate) groups: Vec<i32>,
    pub(crate) base_url: Url,
    pub(crate) public_host: String,
    #[serde(default)]
    pub(crate) ports: HashMap<DatabaseType, u16>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct DatabaseHostRegistrationInfo {
    pub(crate) code: Option<String>,
    pub(crate) display: String,
    pub(crate) groups: Vec<GroupRef>,
    pub(crate) base_url: Url,
    pub(crate) public_host: String,
    pub(crate) ports: HashMap<DatabaseType, u16>,
    pub(crate) expires_in: u64,
}

impl From<CreateDatabaseHost> for DatabaseHostRegistration {
    fn from(payload: CreateDatabaseHost) -> Self {
        Self {
            display: payload.display,
            groups: payload.groups,
            public_host: payload.public_host,
            config: SetupAgentConfig {
                base_url: payload.base_url,
                ports: payload.ports,
            },
        }
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct UpdateDatabaseHost {
    #[serde(default)]
    pub(crate) display: Option<String>,
    #[serde(default)]
    pub(crate) groups: Option<Vec<i32>>,
    #[serde(default)]
    pub(crate) url: Option<Url>,
    #[serde(default)]
    pub(crate) public_host: Option<String>,
    #[serde(default)]
    pub(crate) maintenance: Option<bool>,
    #[serde(default)]
    pub(crate) ports: Option<HashMap<DatabaseType, u16>>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct DatabaseInstanceInfo {
    pub(crate) id: Uuid,
    pub(crate) host: Uuid,
    #[serde(rename = "type")]
    pub(crate) kind: DatabaseType,
    pub(crate) display: String,
    pub(crate) project: ProjectId,
    pub(crate) project_slug: String,
    pub(crate) created: chrono::DateTime<chrono::Utc>,
    /// Backups each database of the instance may keep; `null` uses the configured default.
    pub(crate) backup_limit: Option<u32>,
    /// The configured default that applies when `backup_limit` is `null`.
    pub(crate) default_backup_limit: u32,
    pub(crate) remote: Option<ApiInstance>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct UpdateDatabaseInstance {
    #[serde(default)]
    pub(crate) display: Option<String>,
    #[serde(default)]
    pub(crate) memory: Option<i64>,
    #[serde(default)]
    pub(crate) swap: Option<i64>,
    #[serde(default)]
    pub(crate) disk: Option<i64>,
    #[serde(default)]
    pub(crate) cpu: Option<f64>,
    #[serde(default)]
    pub(crate) suspended: Option<bool>,
    /// Backups each database may keep.
    #[serde(default)]
    pub(crate) backup_limit: Option<u32>,
    /// Resets the backup limit to the configured default; overrides `backup_limit`.
    #[serde(default)]
    pub(crate) reset_backup_limit: bool,
}

define_path_variable!(code "The database host registration code");

#[service(path = "/admin/database", tag = "database", no_sdk)]
pub(crate) impl DatabaseAdminService for Backend {
    /// Lists every registered database host.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_VIEW`].
    #[route("/hosts", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_database_hosts(
        &self,
        #[special] auth: Authentication,
    ) -> Result<Vec<DatabaseHostInfo>, _> {
        auth.require::<_, _, ListDatabaseHostsError>((), AdminPermissions::DATABASE_HOSTS_VIEW)?;

        let mut ports = host::ports(&*self.database).await?;
        let labels = group_labels(&*self.database).await?;

        Ok(host::list(&*self.database)
            .await?
            .into_iter()
            .map(|row| DatabaseHostInfo {
                ports: ports.remove(&row.id).unwrap_or_default(),
                groups: group_refs(&labels, row.groups),
                id: row.id,
                display: row.display,
                url: row.url,
                public_host: row.public_host,
                maintenance: row.maintenance,
                instance_count: row.instance_count,
            })
            .collect())
    }

    /// Creates a new setup code for a database host.
    ///
    /// The agent pulls its config during setup (`GET /internal/database_agent/config`)
    /// using the returned code and registers itself against it.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, os::failure,
        group::not_found, input::name_invalid, db::failure <- [sql:*], cache::failure <- [redis:*])]
    async fn create_database_host(
        &self,
        #[special] auth: Authentication,
        mut payload: CreateDatabaseHost,
    ) -> Result<String, _> {
        auth.require::<_, _, CreateDatabaseHostError>((), AdminPermissions::DATABASE_HOSTS_MANAGE)?;

        payload.display =
            display_name(&payload.display).ok_or(CreateDatabaseHostError::InputNameInvalid)?;

        if !all_groups_exist(&*self.database, &payload.groups).await? {
            return Err(CreateDatabaseHostError::GroupNotFound);
        }

        self.create_registration::<_, CreateDatabaseHostError>(&DatabaseHostRegistration::from(
            payload,
        ))
        .await
    }

    /// Lists the database host registrations that are still waiting for an agent
    /// to set itself up.
    ///
    /// Expired registrations are pruned and never returned. The setup code is
    /// only included for callers holding [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_VIEW`].
    #[route("/hosts/registrations", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*])]
    async fn list_database_host_registrations(
        &self,
        #[special] auth: Authentication,
    ) -> Result<Vec<DatabaseHostRegistrationInfo>, _> {
        auth.require::<_, _, ListDatabaseHostRegistrationsError>(
            (),
            AdminPermissions::DATABASE_HOSTS_VIEW,
        )?;
        let reveal_code = auth.has((), AdminPermissions::DATABASE_HOSTS_MANAGE);

        let labels = group_labels(&*self.database).await?;

        Ok(self
            .list_registrations::<DatabaseHostRegistration>()
            .await?
            .into_iter()
            .map(
                |Pending {
                     code,
                     registration,
                     expires_in,
                 }| DatabaseHostRegistrationInfo {
                    code: reveal_code.then_some(code),
                    display: registration.display,
                    groups: group_refs(&labels, registration.groups),
                    base_url: registration.config.base_url,
                    public_host: registration.public_host,
                    ports: registration.config.ports,
                    expires_in,
                },
            )
            .collect())
    }

    /// Replaces the intended config of a database host registration that has not
    /// been claimed yet.
    ///
    /// The setup code and its expiry stay untouched, so an agent that has not
    /// pulled its config yet picks up the new one.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/registrations/{code}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable}, database::host_not_found,
        group::not_found, input::name_invalid, db::failure <- [sql:*], cache::failure <- [redis:*])]
    async fn update_database_host_registration(
        &self,
        #[special] auth: Authentication,
        code: String,
        mut payload: CreateDatabaseHost,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateDatabaseHostRegistrationError>(
            (),
            AdminPermissions::DATABASE_HOSTS_MANAGE,
        )?;

        payload.display = display_name(&payload.display)
            .ok_or(UpdateDatabaseHostRegistrationError::InputNameInvalid)?;

        if !all_groups_exist(&*self.database, &payload.groups).await? {
            return Err(UpdateDatabaseHostRegistrationError::GroupNotFound);
        }

        self.update_registration(&code, &DatabaseHostRegistration::from(payload))
            .await?
            .then_some(())
            .ok_or(UpdateDatabaseHostRegistrationError::DatabaseHostNotFound)
    }

    /// Restarts the expiry countdown of a database host registration that has not
    /// been claimed yet, so the same setup code stays usable.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/registrations/{code}/extend", method = POST)]
    #[error(auth::{permission_denied, unreachable}, database::host_not_found,
        db::failure <- [sql:*], cache::failure <- [redis:*])]
    async fn extend_database_host_registration(
        &self,
        #[special] auth: Authentication,
        code: String,
    ) -> Result<(), _> {
        auth.require::<_, _, ExtendDatabaseHostRegistrationError>(
            (),
            AdminPermissions::DATABASE_HOSTS_MANAGE,
        )?;

        self.extend_registration::<DatabaseHostRegistration>(&code)
            .await?
            .then_some(())
            .ok_or(ExtendDatabaseHostRegistrationError::DatabaseHostNotFound)
    }

    /// Updates a registered database host.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/{host_id}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable}, database::host_not_found <- [sql:not_found],
        group::not_found <- [sql:foreign_key], input::name_invalid, db::failure <- [sql:*])]
    async fn update_database_host(
        &self,
        #[special] auth: Authentication,
        host_id: Uuid,
        payload: UpdateDatabaseHost,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateDatabaseHostError>((), AdminPermissions::DATABASE_HOSTS_MANAGE)?;

        let display = payload
            .display
            .map(|display| display_name(&display).ok_or(UpdateDatabaseHostError::InputNameInvalid))
            .transpose()?;

        let changes = HostChanges {
            display,
            url: payload.url.map(|url| url.to_string()),
            public_host: payload.public_host,
            maintenance: payload.maintenance,
        };

        let backend = self.clone();
        let mut conn = self.database.acquire().await?;
        conn.transaction(|tx| {
            Box::pin(async move {
                if !changes.update(&mut **tx, host_id).await? {
                    return Err(UpdateDatabaseHostError::DatabaseHostNotFound);
                }
                if let Some(groups) = payload.groups {
                    host::replace_groups(tx, host_id, &groups).await?;
                }
                if let Some(ports) = payload.ports {
                    host::replace_ports(tx, host_id, &ports).await?;
                }
                backend.sync(tx, SyncTarget::DatabaseHosts).await?;
                Ok(())
            })
        })
        .await
    }

    /// Unregisters a database host that carries no instances.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/{host_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, database::{host_not_found, host_not_empty},
        db::failure <- [sql:*])]
    async fn delete_database_host(
        &self,
        #[special] auth: Authentication,
        host_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteDatabaseHostError>((), AdminPermissions::DATABASE_HOSTS_MANAGE)?;

        if host::instance_count(&*self.database, host_id).await? > 0 {
            return Err(DeleteDatabaseHostError::DatabaseHostNotEmpty);
        }
        if !host::delete(&*self.database, host_id).await? {
            return Err(DeleteDatabaseHostError::DatabaseHostNotFound);
        }

        self.resync(SyncTarget::DatabaseHosts).await?;

        Ok(())
    }

    /// Lists the database instances of a host, enriched with their live state.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_VIEW`].
    #[route("/hosts/{host_id}/instances", method = GET)]
    #[error(auth::{permission_denied, unreachable}, database::host_not_found,
        db::failure <- [sql:*])]
    async fn list_database_instances(
        &self,
        #[special] auth: Authentication,
        host_id: Uuid,
    ) -> Result<Vec<DatabaseInstanceInfo>, _> {
        auth.require::<_, _, ListDatabaseInstancesError>(
            (),
            AdminPermissions::DATABASE_HOSTS_VIEW,
        )?;

        let host = self
            .database_host(host_id)
            .await
            .ok_or(ListDatabaseInstancesError::DatabaseHostNotFound)?;

        let remote = host
            .sdk
            .list_instances()
            .await
            .inspect_err(|err| tracing::warn!("Unable to list the remote instances: {err:?}"))
            .unwrap_or_default();

        Ok(instance::list_for_host(&*self.database, host_id)
            .await?
            .into_iter()
            .filter_map(|row| {
                Some(DatabaseInstanceInfo {
                    kind: DatabaseType::from_str(&row.kind).ok()?,
                    remote: remote
                        .iter()
                        .find(|instance| instance.data.uuid == row.id)
                        .cloned(),
                    id: row.id,
                    host: row.host,
                    display: row.display,
                    project: row.project,
                    project_slug: row.project_slug,
                    created: row.created,
                    backup_limit: row.backup_limit.map(i32::cast_unsigned),
                    default_backup_limit: self.config.databases.backup_limit,
                })
            })
            .collect())
    }

    /// Renames a database instance and changes its resource and backup limits.
    ///
    /// Projects own their instances but cannot resize or rename them; this is
    /// where that happens.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/{host_id}/instances/{instance_id}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable},
        database::{host_not_found, instance_not_found, agent_error}, input::name_invalid,
        db::failure <- [sql:*])]
    async fn update_database_instance(
        &self,
        #[special] auth: Authentication,
        host_id: Uuid,
        instance_id: Uuid,
        mut payload: UpdateDatabaseInstance,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateDatabaseInstanceError>(
            (),
            AdminPermissions::DATABASE_HOSTS_MANAGE,
        )?;

        payload.display = payload
            .display
            .map(|display| {
                display_name(&display).ok_or(UpdateDatabaseInstanceError::InputNameInvalid)
            })
            .transpose()?;

        let host = self
            .database_host(host_id)
            .await
            .ok_or(UpdateDatabaseInstanceError::DatabaseHostNotFound)?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let changes = InstanceChanges {
                    display: payload.display,
                    backup_limit: if payload.reset_backup_limit {
                        Change::Set(None)
                    } else {
                        payload
                            .backup_limit
                            .map_or(Change::Keep, |limit| Change::Set(Some(limit)))
                    },
                };
                if !changes.update(&mut **tx, instance_id, host_id).await? {
                    return Err(UpdateDatabaseInstanceError::DatabaseInstanceNotFound);
                }

                let update = StoredInstanceUpdate {
                    memory: payload.memory,
                    swap: payload.swap,
                    disk: payload.disk,
                    cpu: payload.cpu,
                    suspended: payload.suspended,
                    ..Default::default()
                };

                host.sdk
                    .update_instance(instance_id, update)
                    .await
                    .map_err(agent_failure::<UpdateDatabaseInstanceError>)?;

                Ok(())
            })
        })
        .await
    }

    /// Deletes a database instance and everything stored in it.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::DATABASE_HOSTS_MANAGE`].
    #[route("/hosts/{host_id}/instances/{instance_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable},
        database::{host_not_found, instance_not_found, agent_error},
        db::failure <- [sql:*])]
    async fn delete_database_instance(
        &self,
        #[special] auth: Authentication,
        host_id: Uuid,
        instance_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteDatabaseInstanceError>(
            (),
            AdminPermissions::DATABASE_HOSTS_MANAGE,
        )?;

        let host = self
            .database_host(host_id)
            .await
            .ok_or(DeleteDatabaseInstanceError::DatabaseHostNotFound)?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                if !instance::delete(&mut **tx, instance_id, Some(host_id)).await? {
                    return Err(DeleteDatabaseInstanceError::DatabaseInstanceNotFound);
                }

                host.sdk
                    .delete_instance(instance_id)
                    .await
                    .map_err(agent_failure::<DeleteDatabaseInstanceError>)?;

                Ok(())
            })
        })
        .await
    }
}
