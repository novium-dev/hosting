use crate::Backend;
use crate::db::node::BackendNode;
use crate::db::project::ProjectId;
use crate::db::server::{ServerCustomization, ServerId, store_template_rel};
use crate::templates::TemplateError;
use crate::utils::task::detached_transaction;
use daemon_common::service::server::ServerBuildPayload;
use futures::StreamExt as _;
use serde::Serialize;
use serde_json::Value;
use sqlx::{query, types::JsonValue};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{error, warn};

const RUNNING_LABELS: [&str; 6] = [
    "running",
    "degraded",
    "unhealthy",
    "starting",
    "restarting",
    "stopping",
];

#[must_use]
pub fn is_running_label(label: &str) -> bool {
    RUNNING_LABELS.contains(&label.to_lowercase().as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServerResyncStatus {
    Updated,
    Migrated,
    NodeMissing,
    NodeFailure,
    TemplateMissing,
    TemplateUnavailable,
    TemplateCorrupted,
    Failure,
}

impl ServerResyncStatus {
    #[must_use]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Updated | Self::Migrated)
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ServerResyncResult {
    pub server: ServerId,
    pub name: String,
    pub project: ProjectId,
    pub template: String,
    pub status: ServerResyncStatus,
    pub restarted: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ServerResyncPreview {
    pub server: ServerId,
    pub name: String,
    pub project: ProjectId,
    pub template: String,
    pub rel: Option<u32>,
    pub target_rel: Option<u32>,
}

struct ResyncTarget {
    id: ServerId,
    name: String,
    project: ProjectId,
    node: uuid::Uuid,
    node_server_id: i32,
    template: String,
    template_extra: Value,
    custom_dockerfile: Option<String>,
    custom_environment: HashMap<String, String>,
    env_file_enabled: bool,
    env_file_path: String,
    auto_start: bool,
}

impl Backend {
    pub async fn preview_resync(
        &self,
        template: Option<&str>,
    ) -> Result<Vec<ServerResyncPreview>, sqlx::Error> {
        let rows = query!(
            r#"SELECT
                id AS "id: ServerId",
                name,
                project AS "project: ProjectId",
                template,
                template_rel
             FROM servers
             WHERE $1::varchar IS NULL OR template = $1
             ORDER BY template, template_rel NULLS FIRST, id"#,
            template
        )
        .fetch_all(&*self.database)
        .await?;

        let templates = self.templates.read().await;
        Ok(rows
            .into_iter()
            .map(|row| ServerResyncPreview {
                target_rel: templates.get(&row.template).map(|template| template.rel()),
                server: row.id,
                name: row.name,
                project: row.project,
                template: row.template,
                rel: row.template_rel.map(i32::cast_unsigned),
            })
            .collect())
    }

    pub async fn resync_servers(
        &self,
        template: Option<&str>,
        restart: bool,
    ) -> Result<Vec<ServerResyncResult>, sqlx::Error> {
        const CONCURRENCY: usize = 8;

        let targets = query!(
            r#"SELECT
                id AS "id: ServerId",
                name,
                project AS "project: ProjectId",
                node,
                node_server_id,
                template,
                template_extra AS "template_extra: JsonValue",
                custom_dockerfile,
                custom_environment AS "custom_environment: JsonValue",
                env_file_enabled AS "env_file_enabled: bool",
                env_file_path,
                auto_start AS "auto_start: bool"
             FROM servers
             WHERE $1::varchar IS NULL OR template = $1
             ORDER BY id"#,
            template
        )
        .fetch_all(&*self.database)
        .await
        .inspect_err(|err| error!("Unable to list servers for template resync: {err:?}"))?
        .into_iter()
        .map(|row| ResyncTarget {
            id: row.id,
            name: row.name,
            project: row.project,
            node: row.node,
            node_server_id: row.node_server_id,
            template: row.template,
            template_extra: row.template_extra,
            custom_dockerfile: row.custom_dockerfile,
            auto_start: row.auto_start,
            env_file_enabled: row.env_file_enabled,
            env_file_path: row.env_file_path,
            custom_environment: serde_json::from_value(row.custom_environment).unwrap_or_else(
                |err| {
                    warn!(
                        "Skipping the unreadable custom environment of server {}: {err:?}",
                        row.id
                    );
                    HashMap::new()
                },
            ),
        });

        Ok(
            futures::stream::iter(targets.map(|target| self.resync_server(target, restart)))
                .buffered(CONCURRENCY)
                .collect::<Vec<_>>()
                .await,
        )
    }

    async fn resync_server(&self, target: ResyncTarget, restart: bool) -> ServerResyncResult {
        let result = |status, restarted| ServerResyncResult {
            server: target.id,
            name: target.name.clone(),
            project: target.project,
            template: target.template.clone(),
            status,
            restarted,
        };

        let Some(node) = self.nodes.read().await.get(&target.node).cloned() else {
            warn!(
                "Skipping resync of server {}: node {} is not registered",
                target.id, target.node
            );
            return result(ServerResyncStatus::NodeMissing, false);
        };

        let Some(template) = self.templates.read().await.get(&target.template).cloned() else {
            warn!(
                "Skipping resync of server {}: template {} does not exist",
                target.id, target.template
            );
            return result(ServerResyncStatus::TemplateMissing, false);
        };

        let node_server_id = target.node_server_id.cast_unsigned();

        let (mut build, migrated_extra) = match template
            .extra_to_build_payload(self.cache.clone(), target.template_extra.clone())
            .await
        {
            Ok(build) => (build, None),
            Err(TemplateError::Corrupted) => {
                let defaults = match template.default_extra(self.cache.clone()).await {
                    Ok(defaults) => defaults,
                    Err(err) => {
                        error!(
                            "Unable to load defaults of template {}: {err:?}",
                            target.template
                        );
                        return result(ServerResyncStatus::TemplateUnavailable, false);
                    }
                };

                let migrated = merge_defaults(&defaults, &target.template_extra);
                match template
                    .extra_to_build_payload(self.cache.clone(), migrated.clone())
                    .await
                {
                    Ok(build) => (build, Some(migrated)),
                    Err(err) => {
                        error!(
                            "Unable to rebuild server {} even after migration: {err:?}",
                            target.id
                        );
                        return result(ServerResyncStatus::TemplateCorrupted, false);
                    }
                }
            }
            Err(TemplateError::Unavailable) => {
                return result(ServerResyncStatus::TemplateUnavailable, false);
            }
            Err(TemplateError::Redis(err)) => {
                error!("Unable to rebuild server {}: {err:?}", target.id);
                return result(ServerResyncStatus::Failure, false);
            }
        };

        match self.port_environment(&*self.database, target.id).await {
            Ok(environment) => build.environment.extend(environment),
            Err(err) => {
                error!("Unable to load ports of server {}: {err:?}", target.id);
                return result(ServerResyncStatus::Failure, false);
            }
        }

        let build = ServerCustomization {
            server: target.id,
            template: &*template,
            dockerfile: target.custom_dockerfile.as_deref(),
            environment: &target.custom_environment,
            env_file: target
                .env_file_enabled
                .then_some(target.env_file_path.as_str()),
        }
        .apply(build);

        if let Err(status) = self
            .push_build(
                target.id,
                Arc::clone(&node),
                node_server_id,
                build,
                target.auto_start,
                template.rel(),
                migrated_extra.clone(),
            )
            .await
        {
            return result(status, false);
        }

        let status = if migrated_extra.is_some() {
            ServerResyncStatus::Migrated
        } else {
            ServerResyncStatus::Updated
        };

        if !restart {
            return result(status, false);
        }

        let running = node
            .server_status(node_server_id)
            .await
            .is_ok_and(|status| is_running_label(&status.state.label));

        if !running {
            return result(status, false);
        }

        match node.restart_server(node_server_id).await {
            Ok(()) => result(status, true),
            Err(err) => {
                error!(
                    "Unable to restart server {} after resync: {err:?}",
                    target.id
                );
                result(status, false)
            }
        }
    }
}

enum PushFailure {
    Database(sqlx::Error),
    Node,
}

impl From<sqlx::Error> for PushFailure {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl Backend {
    #[expect(
        clippy::too_many_arguments,
        reason = "everything is moved into the detached transaction"
    )]
    async fn push_build(
        &self,
        server_id: ServerId,
        node: Arc<BackendNode>,
        node_server_id: u32,
        build: ServerBuildPayload,
        auto_start: bool,
        rel: u32,
        migrated_extra: Option<Value>,
    ) -> Result<(), ServerResyncStatus> {
        let pushed = async {
            detached_transaction(&self.database, move |tx| {
                Box::pin(async move {
                    if let Some(extra) = migrated_extra {
                        query!(
                            "UPDATE servers SET template_extra = $1 WHERE id = $2",
                            extra,
                            &server_id
                        )
                        .execute(&mut **tx)
                        .await?;
                    }

                    store_template_rel(&mut **tx, server_id, rel).await?;

                    node.update_server(
                        node_server_id,
                        None,
                        Some(build),
                        None,
                        None,
                        None,
                        Some(auto_start),
                    )
                    .await
                    .map_err(|err| {
                        error!("Node refused the resync of server {server_id}: {err:?}");
                        PushFailure::Node
                    })?;

                    Ok(())
                })
            })
            .await
        }
        .await;

        pushed.map_err(|failure| match failure {
            PushFailure::Database(err) => {
                error!("Unable to store the resync of server {server_id}: {err:?}");
                ServerResyncStatus::Failure
            }
            PushFailure::Node => ServerResyncStatus::NodeFailure,
        })
    }
}

fn merge_defaults(defaults: &Value, current: &Value) -> Value {
    match (defaults, current) {
        (Value::Object(defaults), Value::Object(current)) => {
            let mut merged = defaults.clone();
            for (key, value) in current {
                let merged_value = defaults
                    .get(key)
                    .map_or_else(|| value.clone(), |default| merge_defaults(default, value));
                merged.insert(key.clone(), merged_value);
            }
            Value::Object(merged)
        }
        (_, current) => current.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_daemon_labels() {
        assert!(is_running_label("Running"));
        assert!(is_running_label("Degraded"));
        assert!(is_running_label("Stopping"));
        assert!(!is_running_label("Stopped"));
        assert!(!is_running_label("Locked"));
    }
}
