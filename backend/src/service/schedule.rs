use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, ServerPermissions};
use crate::db::server::schedule::{
    self, MAX_SCHEDULE_NAME, MAX_SCHEDULE_TASKS, MAX_SERVER_SCHEDULES, ScheduleFields,
    SchedulePolicy, ScheduleTask, next_run, normalize_cron, parse_cron,
};
use crate::db::server::{self, Server, ServerId};
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::error_node_failure::FromNodeFailure;
use crate::service::error_server_not_found::FromServerNotFound;
use crate::service::schedule::schedule_service_error::{
    CreateScheduleError, DeleteScheduleError, ListSchedulesError, RunScheduleError,
    UpdateScheduleError,
};
use crate::service::*;
use crate::utils::task::detached_transaction;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use core::str::FromStr as _;
use daemon_common::service::schedule::SchedulePayload;
use daemon_common::service::schedule::schedule_service_error::{
    CreateScheduleError as NodeCreateScheduleError, DeleteScheduleError as NodeDeleteScheduleError,
    RunScheduleError as NodeRunScheduleError, UpdateScheduleError as NodeUpdateScheduleError,
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use tracing::error;
use zelus::service;

const MINECRAFT_FEATURE: &str = "minecraft_commands";

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub(crate) struct ScheduleInfo {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) policy: SchedulePolicy,
    pub(crate) cron: String,
    pub(crate) timezone: String,
    pub(crate) tasks: Vec<ScheduleTask>,
    pub(crate) next_run: Option<DateTime<Utc>>,
    pub(crate) synchronized: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct SchedulePayloadRequest {
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) policy: SchedulePolicy,
    pub(crate) cron: String,
    pub(crate) timezone: String,
    pub(crate) tasks: Vec<ScheduleTask>,
}

struct ValidSchedule {
    name: String,
    cron: String,
    timezone: String,
    tasks: Vec<ScheduleTask>,
}

impl ValidSchedule {
    fn fields<'a>(&'a self, payload: &SchedulePayloadRequest) -> ScheduleFields<'a> {
        ScheduleFields {
            name: &self.name,
            enabled: payload.enabled,
            policy: payload.policy,
            cron: &self.cron,
            timezone: &self.timezone,
            tasks: &self.tasks,
        }
    }

    fn node_payload(
        &self,
        payload: &SchedulePayloadRequest,
        backup_limit: Option<u32>,
    ) -> Option<SchedulePayload> {
        node_schedule_payload(
            payload.policy,
            &self.cron,
            &self.timezone,
            self.tasks.iter().cloned(),
            backup_limit,
        )
    }
}

fn node_schedule_payload(
    policy: SchedulePolicy,
    cron: &str,
    timezone: &str,
    tasks: impl Iterator<Item = ScheduleTask>,
    backup_limit: Option<u32>,
) -> Option<SchedulePayload> {
    Some(SchedulePayload {
        policy: policy.into(),
        schedule: parse_cron(cron)?,
        timezone: Tz::from_str(timezone).ok()?,
        steps: tasks.map(|task| task.compile(backup_limit)).collect(),
    })
}

trait FromScheduleValidation: Sized {
    fn name_invalid() -> Self;
    fn cron_invalid() -> Self;
    fn timezone_invalid() -> Self;
    fn tasks_invalid() -> Self;
    fn minecraft_unsupported() -> Self;
    fn retention_invalid() -> Self;
    fn node_failure() -> Self;
}

impl Backend {
    async fn validate_schedule<E: FromScheduleValidation>(
        &self,
        server: &Server,
        payload: &SchedulePayloadRequest,
        bypasses_limits: bool,
    ) -> Result<ValidSchedule, E> {
        let name = payload.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > MAX_SCHEDULE_NAME {
            return Err(E::name_invalid());
        }

        let cron = normalize_cron(&payload.cron);
        if parse_cron(&cron).is_none() {
            return Err(E::cron_invalid());
        }

        let timezone = Tz::from_str(&payload.timezone)
            .map_err(|_err| E::timezone_invalid())?
            .to_string();

        if payload.tasks.is_empty()
            || payload.tasks.len() > MAX_SCHEDULE_TASKS
            || !payload.tasks.iter().all(ScheduleTask::is_complete)
        {
            return Err(E::tasks_invalid());
        }

        if payload.tasks.iter().any(ScheduleTask::requires_minecraft)
            && !server
                .template
                .enabled_features(self.cache.clone(), server.template_extra.clone())
                .await
                .map_err(|err| {
                    error!(
                        "Unable to resolve the features of server {}: {err:?}",
                        server.id
                    );
                    E::node_failure()
                })?
                .contains(MINECRAFT_FEATURE)
        {
            return Err(E::minecraft_unsupported());
        }

        if !bypasses_limits
            && let Some(limit) = server.backup_limit
            && payload
                .tasks
                .iter()
                .any(|task| task.exceeds_backup_limit(limit))
        {
            return Err(E::retention_invalid());
        }

        Ok(ValidSchedule {
            name,
            cron,
            timezone,
            tasks: payload.tasks.clone(),
        })
    }

    async fn sync_schedule<E: FromScheduleValidation>(
        &self,
        server: &Server,
        enabled: bool,
        node_schedule_id: Option<i32>,
        payload: SchedulePayload,
    ) -> Result<Option<i32>, E> {
        let node_failure = |err: &dyn core::fmt::Debug| {
            error!(
                "The node refused a schedule of server {}: {err:?}",
                server.id
            );
            E::node_failure()
        };

        match (enabled, node_schedule_id) {
            (false, None) => Ok(None),
            (false, Some(id)) => {
                match server
                    .node
                    .delete_schedule(server.node_server_id, id.cast_unsigned())
                    .await
                {
                    Ok(()) | Err(NodeDeleteScheduleError::ServerNotFound) => Ok(None),
                    Err(err) => Err(node_failure(&err)),
                }
            }
            (true, Some(id)) => {
                match server
                    .node
                    .update_schedule(server.node_server_id, id.cast_unsigned(), payload.clone())
                    .await
                {
                    Ok(()) => Ok(Some(id)),
                    Err(NodeUpdateScheduleError::ScheduleNotFound) => {
                        self.create_node_schedule(server, payload).await.map(Some)
                    }
                    Err(err) => Err(node_failure(&err)),
                }
            }
            (true, None) => self.create_node_schedule(server, payload).await.map(Some),
        }
    }

    async fn create_node_schedule<E: FromScheduleValidation>(
        &self,
        server: &Server,
        payload: SchedulePayload,
    ) -> Result<i32, E> {
        server
            .node
            .create_schedule(server.node_server_id, payload)
            .await
            .map(u32::cast_signed)
            .map_err(|err: NodeCreateScheduleError| {
                error!(
                    "The node refused to create a schedule for server {}: {err:?}",
                    server.id
                );
                E::node_failure()
            })
    }
}

impl Backend {
    pub(crate) async fn push_schedule_backup_limit<E: From<sqlx::Error> + FromNodeFailure>(
        &self,
        conn: &mut PgConnection,
        server: &Server,
        backup_limit: Option<u32>,
    ) -> Result<(), E> {
        for schedule in schedule::list_synchronized(conn, server.id).await? {
            if !schedule.tasks.iter().any(ScheduleTask::creates_backups) {
                continue;
            }

            let Some(payload) = node_schedule_payload(
                schedule.policy,
                &schedule.cron,
                &schedule.timezone,
                schedule.tasks.into_iter(),
                backup_limit,
            ) else {
                error!(
                    "Schedule {} of server {} no longer compiles",
                    schedule.id, server.id
                );
                continue;
            };

            match server
                .node
                .update_schedule(
                    server.node_server_id,
                    schedule.node_schedule_id.cast_unsigned(),
                    payload,
                )
                .await
            {
                Ok(()) | Err(NodeUpdateScheduleError::ScheduleNotFound) => {}
                Err(err) => {
                    error!(
                        "The node refused schedule {} of server {}: {err:?}",
                        schedule.id, server.id
                    );
                    return Err(<E as FromNodeFailure>::from());
                }
            }
        }

        Ok(())
    }
}

#[service(path = "/server/{server_id}/schedules", tag = "schedule", no_sdk)]
pub(crate) impl ScheduleService for Backend {
    /// Lists the server's schedules, with the next time each enabled one fires.
    ///
    /// `synchronized` is false while the node does not hold the schedule, which
    /// only happens when it is disabled or a previous push failed.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::SCHEDULE_VIEW`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, server::not_found, db::failure <- [sql:*])]
    async fn list_schedules(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
    ) -> Result<Vec<ScheduleInfo>, _> {
        auth.require::<_, _, ListSchedulesError>(server_id, ServerPermissions::SCHEDULE_VIEW)?;

        Ok(schedule::list(&*self.database, server_id)
            .await?
            .into_iter()
            .map(|row| ScheduleInfo {
                next_run: row
                    .enabled
                    .then(|| next_run(&row.cron, &row.timezone))
                    .flatten(),
                synchronized: row.node_schedule_id.is_some(),
                id: row.id,
                name: row.name,
                enabled: row.enabled,
                policy: row.policy,
                cron: row.cron,
                timezone: row.timezone,
                tasks: row.tasks,
            })
            .collect())
    }

    /// Creates a schedule and pushes it to the server's node.
    ///
    /// The cron expression may carry five fields (minute first) or six (second
    /// first); a five-field expression is stored as running at second zero.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::SCHEDULE_MANAGE`],
    /// [`ServerPermissions::POWER`] for a power task,
    /// [`ServerPermissions::TERMINAL_WRITE`] for a console command task,
    /// [`AdminPermissions::SERVER_MANAGE`] for a container command task,
    /// [`ServerPermissions::BACKUP_CREATE`] for a backup task,
    /// [`ServerPermissions::BACKUP_DELETE`] for a task with a retention policy
    /// and [`AdminPermissions::BACKUP_STORAGE_SELECT`] for a task that
    /// names a backup storage.
    #[route("", method = PUT)]
    #[error(
        auth::{permission_denied, unreachable},
        server::not_found,
        schedule::{name_invalid, cron_invalid, timezone_invalid, tasks_invalid,
            minecraft_unsupported, retention_invalid, limit_exceeded},
        node::failure,
        db::failure <- [sql:*]
    )]
    async fn create_schedule(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        payload: SchedulePayloadRequest,
    ) -> Result<i32, _> {
        auth.require::<_, _, CreateScheduleError>(server_id, ServerPermissions::SCHEDULE_MANAGE)?;

        require_task_permissions::<CreateScheduleError>(&auth, server_id, &payload.tasks)?;

        let bypasses_limits = auth.has((), AdminPermissions::LIMITS_BYPASS);

        let server = self.find_server::<CreateScheduleError>(server_id).await?;

        let valid = self
            .validate_schedule::<CreateScheduleError>(&server, &payload, bypasses_limits)
            .await?;

        let node_payload = valid
            .node_payload(&payload, server.backup_limit)
            .ok_or(CreateScheduleError::ScheduleCronInvalid)?;

        let backend = self.clone();
        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                if server::lock_project(&mut **tx, server_id).await?.is_none() {
                    return Err(CreateScheduleError::ServerNotFound);
                }

                if !bypasses_limits
                    && schedule::count(&mut **tx, server_id).await? >= MAX_SERVER_SCHEDULES
                {
                    return Err(CreateScheduleError::ScheduleLimitExceeded);
                }

                let schedule_id = valid.fields(&payload).insert(&mut **tx, server_id).await?;

                let node_schedule_id = backend
                    .sync_schedule::<CreateScheduleError>(
                        &server,
                        payload.enabled,
                        None,
                        node_payload,
                    )
                    .await?;

                let stored =
                    schedule::set_node_schedule(&mut **tx, schedule_id, node_schedule_id).await;

                if let Err(err) = stored {
                    if let Some(id) = node_schedule_id
                        && let Err(cleanup) = server
                            .node
                            .delete_schedule(server.node_server_id, id.cast_unsigned())
                            .await
                    {
                        error!("Unable to remove the orphaned node schedule: {cleanup:?}");
                    }
                    return Err(err.into());
                }

                Ok(schedule_id)
            })
        })
        .await
    }

    /// Replaces a schedule's configuration and steps.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::SCHEDULE_MANAGE`],
    /// [`ServerPermissions::POWER`] for a power task,
    /// [`ServerPermissions::TERMINAL_WRITE`] for a console command task,
    /// [`AdminPermissions::SERVER_MANAGE`] for a container command task,
    /// [`ServerPermissions::BACKUP_CREATE`] for a backup task,
    /// [`ServerPermissions::BACKUP_DELETE`] for a task with a retention policy
    /// and [`AdminPermissions::BACKUP_STORAGE_SELECT`] for a task that
    /// names a backup storage.
    #[route("/{schedule_id}", method = PATCH)]
    #[error(
        auth::{permission_denied, unreachable},
        server::not_found,
        schedule::{not_found, name_invalid, cron_invalid, timezone_invalid, tasks_invalid,
            minecraft_unsupported, retention_invalid},
        node::failure,
        db::failure <- [sql:*]
    )]
    async fn update_schedule(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        schedule_id: i32,
        payload: SchedulePayloadRequest,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateScheduleError>(server_id, ServerPermissions::SCHEDULE_MANAGE)?;

        require_task_permissions::<UpdateScheduleError>(&auth, server_id, &payload.tasks)?;

        let bypasses_limits = auth.has((), AdminPermissions::LIMITS_BYPASS);

        let server = self.find_server::<UpdateScheduleError>(server_id).await?;

        let valid = self
            .validate_schedule::<UpdateScheduleError>(&server, &payload, bypasses_limits)
            .await?;

        let node_payload = valid
            .node_payload(&payload, server.backup_limit)
            .ok_or(UpdateScheduleError::ScheduleCronInvalid)?;

        let backend = self.clone();
        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let current_node_schedule_id = valid
                    .fields(&payload)
                    .update(&mut **tx, server_id, schedule_id)
                    .await?
                    .ok_or(UpdateScheduleError::ScheduleNotFound)?;

                let node_schedule_id = backend
                    .sync_schedule::<UpdateScheduleError>(
                        &server,
                        payload.enabled,
                        current_node_schedule_id,
                        node_payload,
                    )
                    .await?;

                schedule::set_node_schedule(&mut **tx, schedule_id, node_schedule_id).await?;

                Ok(())
            })
        })
        .await
    }

    /// Runs a schedule's steps on the node right now, whatever its cron says.
    ///
    /// The run policy is not consulted, so the steps run even when the server is
    /// in a state an unattended run would have skipped. The node executes them
    /// in the background; this answers as soon as it has accepted the request.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::SCHEDULE_MANAGE`] and the permissions its
    /// tasks would need to be created.
    #[route("/{schedule_id}/run", method = POST)]
    #[error(
        auth::{permission_denied, unreachable},
        server::not_found,
        schedule::{not_found, not_synchronized},
        node::failure,
        db::failure <- [sql:*]
    )]
    async fn run_schedule(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        schedule_id: i32,
    ) -> Result<(), _> {
        auth.require::<_, _, RunScheduleError>(server_id, ServerPermissions::SCHEDULE_MANAGE)?;

        let server = self.find_server::<RunScheduleError>(server_id).await?;

        let schedule = schedule::find_runnable(&*self.database, server_id, schedule_id)
            .await?
            .ok_or(RunScheduleError::ScheduleNotFound)?;

        require_task_permissions::<RunScheduleError>(&auth, server_id, &schedule.tasks)?;

        let node_schedule_id = schedule
            .node_schedule_id
            .ok_or(RunScheduleError::ScheduleNotSynchronized)?;

        server
            .node
            .run_schedule(server.node_server_id, node_schedule_id.cast_unsigned())
            .await
            .map_err(|err| match err {
                NodeRunScheduleError::ServerNotFound => RunScheduleError::ServerNotFound,
                NodeRunScheduleError::ScheduleNotFound => RunScheduleError::ScheduleNotFound,
                NodeRunScheduleError::Communication(_)
                | NodeRunScheduleError::AuthInvalid
                | NodeRunScheduleError::SqlFailure => {
                    error!("The node refused to run schedule {schedule_id}: {err:?}");
                    RunScheduleError::NodeFailure
                }
            })
    }

    /// Deletes a schedule and stops the node from running it.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::SCHEDULE_MANAGE`].
    #[route("/{schedule_id}", method = DELETE)]
    #[error(
        auth::{permission_denied, unreachable},
        server::not_found,
        schedule::not_found,
        node::failure,
        db::failure <- [sql:*]
    )]
    async fn delete_schedule(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        schedule_id: i32,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteScheduleError>(server_id, ServerPermissions::SCHEDULE_MANAGE)?;

        let server = self.find_server::<DeleteScheduleError>(server_id).await?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let node_schedule_id = schedule::delete(&mut **tx, server_id, schedule_id)
                    .await?
                    .ok_or(DeleteScheduleError::ScheduleNotFound)?;

                if let Some(id) = node_schedule_id {
                    match server
                        .node
                        .delete_schedule(server.node_server_id, id.cast_unsigned())
                        .await
                    {
                        Ok(()) | Err(NodeDeleteScheduleError::ServerNotFound) => {}
                        Err(err) => {
                            error!("The node refused to delete schedule {schedule_id}: {err:?}");
                            return Err(DeleteScheduleError::NodeFailure);
                        }
                    }
                }

                Ok(())
            })
        })
        .await
    }
}

impl FromScheduleValidation for CreateScheduleError {
    fn name_invalid() -> Self {
        Self::ScheduleNameInvalid
    }
    fn cron_invalid() -> Self {
        Self::ScheduleCronInvalid
    }
    fn timezone_invalid() -> Self {
        Self::ScheduleTimezoneInvalid
    }
    fn tasks_invalid() -> Self {
        Self::ScheduleTasksInvalid
    }
    fn minecraft_unsupported() -> Self {
        Self::ScheduleMinecraftUnsupported
    }
    fn retention_invalid() -> Self {
        Self::ScheduleRetentionInvalid
    }
    fn node_failure() -> Self {
        Self::NodeFailure
    }
}

impl FromScheduleValidation for UpdateScheduleError {
    fn name_invalid() -> Self {
        Self::ScheduleNameInvalid
    }
    fn cron_invalid() -> Self {
        Self::ScheduleCronInvalid
    }
    fn timezone_invalid() -> Self {
        Self::ScheduleTimezoneInvalid
    }
    fn tasks_invalid() -> Self {
        Self::ScheduleTasksInvalid
    }
    fn minecraft_unsupported() -> Self {
        Self::ScheduleMinecraftUnsupported
    }
    fn retention_invalid() -> Self {
        Self::ScheduleRetentionInvalid
    }
    fn node_failure() -> Self {
        Self::NodeFailure
    }
}

fn require_task_permissions<E: FromAuthPermissionDenied + FromServerNotFound>(
    auth: &Authentication,
    server_id: ServerId,
    tasks: &[ScheduleTask],
) -> Result<(), E> {
    if tasks.iter().any(ScheduleTask::controls_power) {
        auth.require::<_, _, E>(server_id, ServerPermissions::POWER)?;
    }

    if tasks.iter().any(ScheduleTask::requires_container_access) {
        auth.require::<_, _, E>((), AdminPermissions::SERVER_MANAGE)?;
    }

    if tasks.iter().any(ScheduleTask::runs_console_commands) {
        auth.require::<_, _, E>(server_id, ServerPermissions::TERMINAL_WRITE)?;
    }

    if tasks.iter().any(ScheduleTask::creates_backups) {
        auth.require::<_, _, E>(server_id, ServerPermissions::BACKUP_CREATE)?;
    }

    if tasks.iter().any(ScheduleTask::removes_backups) {
        auth.require::<_, _, E>(server_id, ServerPermissions::BACKUP_DELETE)?;
    }

    if tasks.iter().any(ScheduleTask::selects_backup_storage) {
        auth.require::<_, _, E>((), AdminPermissions::BACKUP_STORAGE_SELECT)?;
    }

    Ok(())
}
