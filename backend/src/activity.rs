use crate::Backend;
use crate::auth::Authentication;
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use core::time::Duration;
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::{PgExecutor, query, query_scalar};
use tracing::{debug, error};

const RETENTION_DAYS: i32 = 30;
const CLEANUP_INTERVAL: Duration = Duration::from_hours(1);

#[must_use]
pub struct Activity {
    event: &'static str,
    project: Option<ProjectId>,
    server: Option<ServerId>,
    properties: Map<String, Value>,
}

impl Activity {
    pub fn server(server: ServerId, event: &'static str) -> Self {
        Self {
            event,
            project: None,
            server: Some(server),
            properties: Map::new(),
        }
    }

    pub fn project(project: ProjectId, event: &'static str) -> Self {
        Self {
            event,
            project: Some(project),
            server: None,
            properties: Map::new(),
        }
    }

    pub fn with(mut self, key: &str, value: impl Serialize) -> Self {
        if let Ok(value) = serde_json::to_value(value) {
            self.properties.insert(key.to_owned(), value);
        }
        self
    }
}

impl Authentication {
    pub async fn log(&self, backend: &Backend, activity: Activity) {
        let Some(actor) = self.user_id() else {
            return;
        };
        let _ = query!(
            r#"INSERT INTO activity_logs (event, actor, api_key, ip, user_agent, project, server, properties)
             SELECT $1, users.id, $3, $4, $5,
                    COALESCE($6, (SELECT servers.project FROM servers WHERE servers.id = $7)),
                    $7, $8
             FROM users
             WHERE users.id = $2 AND NOT users.incognito"#,
            activity.event,
            actor,
            self.api_key_id(),
            self.client.ip.as_deref(),
            self.client.user_agent.as_deref(),
            activity.project.as_ref() as Option<&ProjectId>,
            activity.server.as_ref() as Option<&ServerId>,
            Value::Object(activity.properties),
        )
        .execute(&*backend.database)
        .await
        .inspect_err(|err| error!("Unable to write the activity log: {err:?}"));
    }

    pub async fn activity_actor<'a>(
        &self,
        conn: impl PgExecutor<'a>,
    ) -> Result<Option<i32>, sqlx::Error> {
        let Some(user) = self.user_id() else {
            return Ok(None);
        };
        activity_actor(conn, user).await
    }
}

pub async fn activity_actor<'a>(
    conn: impl PgExecutor<'a>,
    user: i32,
) -> Result<Option<i32>, sqlx::Error> {
    Ok(
        query_scalar!("SELECT incognito FROM users WHERE id = $1", user)
            .fetch_optional(conn)
            .await?
            .filter(|incognito| !incognito)
            .map(|_| user),
    )
}

impl Backend {
    pub fn spawn_activity_cleanup(&self) {
        let backend = self.clone();

        tokio::task::spawn(async move {
            loop {
                let pruned = query!(
                    "DELETE FROM activity_logs WHERE created_at < now() - make_interval(days => $1)",
                    RETENTION_DAYS
                )
                .execute(&*backend.database)
                .await
                .inspect_err(|err| error!("Unable to prune the activity log: {err:?}"))
                .map_or(0, |result| result.rows_affected());

                if pruned > 0 {
                    debug!("Pruned {pruned} activity log entries");
                }

                tokio::time::sleep(CLEANUP_INTERVAL).await;
            }
        });
    }
}
