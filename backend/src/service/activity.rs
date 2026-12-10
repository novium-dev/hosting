use super::*;
use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{ManagementPermissions, ProjectPermissions, ServerPermissions};
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use crate::service::activity::activity_service_error::{
    ListProjectActivityError, ListServerActivityError,
};
use crate::utils::{PageSplit, Paged};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{query, query_scalar};
use zelus::{define_query_variable, service};

define_query_variable!(event "Only include entries whose event starts with this prefix");
define_query_variable!(actor "Only include entries of this user");

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ActivityActor {
    pub(crate) id: i32,
    pub(crate) username: String,
    pub(crate) avatar_url: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ActivityEntry {
    pub(crate) id: i64,
    pub(crate) event: String,
    pub(crate) actor: Option<ActivityActor>,
    pub(crate) api_key: bool,
    pub(crate) ip: Option<String>,
    pub(crate) project: Option<String>,
    pub(crate) server: Option<String>,
    pub(crate) server_name: Option<String>,
    #[schema(value_type = Object)]
    pub(crate) properties: Value,
    pub(crate) hidden: bool,
    pub(crate) created_at: DateTime<Utc>,
}

#[derive(Default)]
pub(crate) struct ActivityFilter {
    pub(crate) server: Option<ServerId>,
    pub(crate) project: Option<ProjectId>,
    pub(crate) event: Option<String>,
    pub(crate) actor: Option<i32>,
}

#[service(path = "/activity", tag = "activity", no_sdk)]
pub(crate) impl ActivityService for Backend {
    /// Lists the activity log of a server, newest first.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::ACTIVITY_VIEW`].
    #[route("/server/{server_id}", method = GET, raw, query = [ event, actor ])]
    #[error(auth::{permission_denied, unreachable}, server::not_found, db::failure <- [sql:*])]
    async fn list_server_activity(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
        server_id: ServerId,
        event: Option<String>,
        actor: Option<i32>,
    ) -> Result<Paged<ActivityEntry>, _> {
        auth.require::<_, _, ListServerActivityError>(server_id, ServerPermissions::ACTIVITY_VIEW)?;
        Ok(self
            .query_activity(
                &auth,
                page,
                ActivityFilter {
                    server: Some(server_id),
                    event,
                    actor,
                    ..ActivityFilter::default()
                },
            )
            .await?)
    }

    /// Lists the activity log of a project, newest first. Actions on its servers are
    /// only part of the servers' activity logs.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::ACTIVITY_VIEW`].
    #[route("/project/{project_id}", method = GET, raw, query = [ event, actor ])]
    #[error(auth::{permission_denied, unreachable}, project::not_found, db::failure <- [sql:*])]
    async fn list_project_activity(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
        project_id: ProjectId,
        event: Option<String>,
        actor: Option<i32>,
    ) -> Result<Paged<ActivityEntry>, _> {
        auth.require::<_, _, ListProjectActivityError>(
            project_id,
            ProjectPermissions::ACTIVITY_VIEW,
        )?;
        Ok(self
            .query_activity(
                &auth,
                page,
                ActivityFilter {
                    project: Some(project_id),
                    event,
                    actor,
                    ..ActivityFilter::default()
                },
            )
            .await?)
    }
}

impl Backend {
    pub(crate) async fn query_activity(
        &self,
        auth: &Authentication,
        page: Option<PageSplit>,
        filter: ActivityFilter,
    ) -> Result<Paged<ActivityEntry>, sqlx::Error> {
        let privileged = auth.has((), ManagementPermissions::ACTIVITY_VIEW);
        let viewer = auth.user_id();
        let event = filter.event.filter(|event| !event.is_empty()).map(|event| {
            format!(
                "{}%",
                event
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
        let server = filter.server.as_ref().map(ToString::to_string);
        let project = filter.project.as_ref().map(ToString::to_string);

        let entries = query!(
            r#"SELECT
                activity_logs.id,
                activity_logs.event,
                activity_logs.actor,
                users.username AS "username?",
                users.avatar_url AS "avatar_url?",
                activity_logs.api_key IS NOT NULL AS "api_key!",
                activity_logs.ip,
                activity_logs.project,
                activity_logs.server,
                servers.name AS "server_name?",
                activity_logs.properties,
                activity_logs.hidden,
                activity_logs.created_at
             FROM activity_logs
             LEFT JOIN users ON users.id = activity_logs.actor
             LEFT JOIN servers ON servers.id = activity_logs.server
             WHERE ($1::text IS NULL OR activity_logs.server = $1)
               AND ($2::text IS NULL OR (activity_logs.project = $2 AND activity_logs.server IS NULL))
               AND ($3 OR NOT activity_logs.hidden)
               AND ($4::text IS NULL OR activity_logs.event LIKE $4)
               AND ($5::integer IS NULL OR activity_logs.actor = $5)
             ORDER BY activity_logs.created_at DESC, activity_logs.id DESC
             LIMIT $6 OFFSET $7"#,
            server,
            project,
            privileged,
            event,
            filter.actor,
            page.map(PageSplit::sql_limit),
            PageSplit::sql_offset(page),
        )
        .fetch_all(&*self.database)
        .await?
        .into_iter()
        .map(|entry| {
            let actor = entry.actor.zip(entry.username).map(|(id, username)| ActivityActor {
                id,
                username,
                avatar_url: entry.avatar_url.unwrap_or_default(),
            });
            let own = viewer.is_some() && viewer == entry.actor;
            ActivityEntry {
                id: entry.id,
                event: entry.event,
                actor,
                api_key: entry.api_key,
                ip: if privileged || own { entry.ip } else { None },
                project: entry.project,
                server: entry.server,
                server_name: entry.server_name,
                properties: entry.properties,
                hidden: entry.hidden,
                created_at: entry.created_at,
            }
        })
        .collect::<Vec<_>>();

        let total = if page.is_some() {
            query_scalar!(
                r#"SELECT COUNT(*) AS "count!"
                 FROM activity_logs
                 WHERE ($1::text IS NULL OR activity_logs.server = $1)
                   AND ($2::text IS NULL OR (activity_logs.project = $2 AND activity_logs.server IS NULL))
                   AND ($3 OR NOT activity_logs.hidden)
                   AND ($4::text IS NULL OR activity_logs.event LIKE $4)
                   AND ($5::integer IS NULL OR activity_logs.actor = $5)"#,
                server,
                project,
                privileged,
                event,
                filter.actor,
            )
            .fetch_one(&*self.database)
            .await?
        } else {
            i64::try_from(entries.len()).unwrap_or(i64::MAX)
        };

        Ok(Paged::from_total(page, total, entries))
    }
}
