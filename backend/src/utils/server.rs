use crate::Backend;
use crate::db::project::ProjectId;
use crate::db::server::resync::is_running_label;
use crate::db::server::{Server, ServerId};
use crate::service::error_backup_limit_exceeded::FromBackupLimitExceeded;
use crate::service::error_backup_no_suitable_storage_found::FromBackupNoSuitableStorageFound;
use crate::service::error_backup_storage_unavailable::FromBackupStorageUnavailable;
use crate::service::error_file_storage_unavailable::FromFileStorageUnavailable;
use crate::service::error_node_failure::FromNodeFailure;
use crate::service::error_server_not_found::FromServerNotFound;
use crate::service::error_server_unavailable::FromServerUnavailable;
use core::fmt::Debug;
use daemon_common::service::backup::backup_service_error::{
    ServerCreateBackupOrderError, ServerListBackupsError,
};
use daemon_common::service::files::files_service_error::WipeServerError;
use daemon_common::service::server::server_service_error::ExecServerError;
use sqlx::{Executor, Postgres, query, types::JsonValue};
use std::collections::HashMap;
use tracing::{error, warn};

const PORT_ENVIRONMENT_PREFIX: &str = "NOVIUM_PORT_";

pub fn rcon_command(command: impl IntoIterator<Item = String>) -> Vec<String> {
    vec![
        "rcon".to_owned(),
        "--host".to_owned(),
        "::1".to_owned(),
        "--port".to_owned(),
        "25575".to_owned(),
        "--password".to_owned(),
        "_".to_owned(),
        "--".to_owned(),
    ]
    .into_iter()
    .chain(command)
    .collect()
}

pub fn node_failure<D: Debug, E: FromNodeFailure>(action: &'static str) -> impl FnOnce(D) -> E {
    move |err| {
        error!("Failed to {action}: {err:?}");
        <E as FromNodeFailure>::from()
    }
}

pub fn port_environment_key(name: &str) -> String {
    let mut key = String::with_capacity(PORT_ENVIRONMENT_PREFIX.len().saturating_add(name.len()));
    key.push_str(PORT_ENVIRONMENT_PREFIX);
    key.extend(name.chars().map(|character| {
        if character.is_ascii_alphanumeric() {
            character.to_ascii_uppercase()
        } else {
            '_'
        }
    }));
    key
}

impl Backend {
    pub async fn port_environment(
        &self,
        conn: impl Executor<'_, Database = Postgres>,
        server_id: ServerId,
    ) -> Result<HashMap<String, String>, sqlx::Error> {
        Ok(query!(
            "SELECT name, internal_port FROM server_ports WHERE server = $1",
            &server_id
        )
        .fetch_all(conn)
        .await?
        .into_iter()
        .map(|row| {
            (
                port_environment_key(&row.name),
                row.internal_port.to_string(),
            )
        })
        .collect())
    }

    pub async fn find_server<E: From<sqlx::Error> + FromServerNotFound>(
        &self,
        id: ServerId,
    ) -> Result<Server, E> {
        self.resolve_server(&*self.database, id)
            .await?
            .ok_or_else(<E as FromServerNotFound>::from)
    }

    pub async fn resolve_server(
        &self,
        conn: impl Executor<'_, Database = Postgres>,
        id: ServerId,
    ) -> Result<Option<Server>, sqlx::Error> {
        match query!(
            r#"SELECT
                        id AS "id: ServerId",
                        node,
                        node_server_id,
                        group_id,
                        project AS "project: ProjectId",
                        name,
                        suspended AS "suspended: bool",
                        suspension_reason,
                        custom_dockerfile,
                        custom_environment AS "custom_environment: JsonValue",
                        env_file_enabled AS "env_file_enabled: bool",
                        env_file_path,
                        internet_access AS "internet_access: bool",
                        auto_start AS "auto_start: bool",
                        cpu,
                        ram,
                        swap,
                        pids,
                        disk,
                        backup_limit,
                        template,
                        template_extra AS "template_extra: JsonValue"
                      FROM servers WHERE id = $1"#,
            &id
        )
        .fetch_optional(conn)
        .await?
        {
            Some(server) => {
                let nodes = self.nodes.read().await;
                let Some(node) = nodes.get(&server.node).cloned() else {
                    warn!(
                        "Found server whose node is not in the nodes cache: {}, node: {}",
                        server.id, server.node
                    );
                    return Ok(None);
                };
                drop(nodes);

                let Some(template) = self.templates.read().await.get(&server.template).cloned()
                else {
                    warn!(
                        "Found server whose template is not registered: {}, template: {}",
                        server.id, server.template
                    );
                    return Ok(None);
                };

                Ok(Some(Server {
                    id: server.id,
                    name: server.name,
                    suspended: server.suspended,
                    suspension_reason: server.suspension_reason,
                    custom_dockerfile: server.custom_dockerfile,
                    custom_environment: serde_json::from_value(server.custom_environment)
                        .unwrap_or_else(|err| {
                            warn!(
                                "Found server whose custom environment is unreadable: {}: {err:?}",
                                server.id
                            );
                            HashMap::new()
                        }),
                    env_file_enabled: server.env_file_enabled,
                    env_file_path: server.env_file_path,
                    internet_access: server.internet_access,
                    auto_start: server.auto_start,

                    project: server.project,

                    node,
                    node_server_id: server.node_server_id.cast_unsigned(),
                    group_id: server.group_id,

                    template,
                    template_extra: server.template_extra,

                    cpu: server.cpu,
                    ram: server.ram.map(i32::cast_unsigned),
                    swap: server.swap.map(i32::cast_unsigned),
                    pids: server.pids.map(i32::cast_unsigned),
                    disk: server.disk.map(i64::cast_unsigned),

                    backup_limit: server.backup_limit.map(i32::cast_unsigned),
                }))
            }
            None => Ok(None),
        }
    }

    pub async fn execute_rcon<
        E: From<sqlx::Error> + FromServerNotFound + FromNodeFailure + FromServerUnavailable,
    >(
        &self,
        server_id: ServerId,
        command: Vec<String>,
    ) -> Result<(), E> {
        let server = self.find_server::<E>(server_id).await?;

        server
            .node
            .exec_server(server.node_server_id, rcon_command(command))
            .await
            .map_err(|err| match err {
                ExecServerError::Communication(_) => {
                    error!("Failed to request server command executing: {:?}", err);
                    <E as FromNodeFailure>::from()
                }
                ExecServerError::AuthInvalid | ExecServerError::SqlFailure => {
                    error!("Failed to execute command in server: {:?}", err);
                    <E as FromNodeFailure>::from()
                }
                ExecServerError::ServerNotFound => <E as FromServerNotFound>::from(),
                ExecServerError::ServerMutexLocked => <E as FromServerUnavailable>::from(),
            })
    }
}

impl Server {
    pub async fn is_running(&self) -> bool {
        self.node
            .server_status(self.node_server_id)
            .await
            .is_ok_and(|status| is_running_label(&status.state.label))
    }

    pub async fn backup_limit_reached(
        &self,
        limit: Option<u32>,
    ) -> Result<bool, ServerListBackupsError> {
        let Some(limit) = limit else {
            return Ok(false);
        };
        let used = self
            .node
            .server_list_backups(self.node_server_id)
            .await?
            .len();
        Ok(used as u64 >= u64::from(limit))
    }

    pub async fn ensure_backup_slot<E>(&self, bypass_limit: bool) -> Result<(), E>
    where
        E: FromBackupStorageUnavailable + FromBackupLimitExceeded + FromNodeFailure,
    {
        let limit = self.backup_limit.filter(|_| !bypass_limit);
        let reached = self
            .backup_limit_reached(limit)
            .await
            .map_err(|err| match err {
                ServerListBackupsError::StorageMutexLocked => {
                    <E as FromBackupStorageUnavailable>::from()
                }
                failure @ (ServerListBackupsError::Communication(_)
                | ServerListBackupsError::AuthInvalid
                | ServerListBackupsError::StorageNotFound
                | ServerListBackupsError::SqlFailure
                | ServerListBackupsError::StorageFailure) => {
                    error!("Failed to list backups of server {}: {failure:?}", self.id);
                    <E as FromNodeFailure>::from()
                }
            })?;

        if reached {
            Err(<E as FromBackupLimitExceeded>::from())
        } else {
            Ok(())
        }
    }

    pub async fn create_backup<E>(&self, name: Option<String>) -> Result<i64, E>
    where
        E: FromBackupStorageUnavailable + FromBackupNoSuitableStorageFound + FromNodeFailure,
    {
        self.node
            .server_create_backup_order(self.node_server_id, name)
            .await
            .map_err(|err| match err {
                ServerCreateBackupOrderError::StorageMutexLocked => {
                    <E as FromBackupStorageUnavailable>::from()
                }
                ServerCreateBackupOrderError::BackupStorageNoSuitableFound => {
                    <E as FromBackupNoSuitableStorageFound>::from()
                }
                failure @ (ServerCreateBackupOrderError::Communication(_)
                | ServerCreateBackupOrderError::AuthInvalid
                | ServerCreateBackupOrderError::StorageNotFound
                | ServerCreateBackupOrderError::SqlFailure
                | ServerCreateBackupOrderError::StorageFailure) => {
                    error!("Failed to back up server {}: {failure:?}", self.id);
                    <E as FromNodeFailure>::from()
                }
            })
    }

    pub async fn wipe_files<E: FromFileStorageUnavailable + FromNodeFailure>(
        &self,
    ) -> Result<(), E> {
        self.node
            .wipe_server(self.node_server_id)
            .await
            .map_err(|err| match err {
                WipeServerError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
                failure @ (WipeServerError::Communication(_)
                | WipeServerError::AuthInvalid
                | WipeServerError::StorageNotFound
                | WipeServerError::StorageFailure
                | WipeServerError::SqlFailure) => {
                    error!("Failed to wipe server {}: {failure:?}", self.id);
                    <E as FromNodeFailure>::from()
                }
            })
    }
}
