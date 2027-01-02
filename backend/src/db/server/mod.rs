use crate::auth::effective::Visibility;
use crate::db::Change;
use crate::db::node::BackendNode;
use crate::db::project::ProjectId;
use crate::define_id;
use crate::templates::{ENV_FILE_ENVIRONMENT, TemplateInner};
use crate::utils::PageSplit;
use daemon_common::service::server::{ServerBuildImage, ServerBuildPayload};
use serde_json::Value;
use sqlx::{Executor, PgExecutor, Postgres, query, query_as, query_scalar};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

pub mod ports;
pub mod provision;
pub mod resources;
pub mod resync;
pub mod schedule;

define_id!(ServerId);

#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the server's flags in the database"
)]
pub struct Server {
    pub node: Arc<BackendNode>,
    pub id: ServerId,
    pub name: String,
    pub node_server_id: u32,
    pub group_id: Option<i32>,
    pub project: ProjectId,
    pub template: Arc<dyn TemplateInner + Send + Sync>,
    pub template_extra: Value,
    pub custom_dockerfile: Option<String>,
    pub custom_environment: HashMap<String, String>,
    pub env_file_enabled: bool,
    pub env_file_path: String,
    pub cpu: Option<f32>,
    pub ram: Option<u32>,
    pub swap: Option<u32>,
    pub pids: Option<u32>,
    pub disk: Option<u64>,
    pub suspended: bool,
    pub suspension_reason: Option<String>,
    pub internet_access: bool,
    pub auto_start: bool,

    pub backup_limit: Option<u32>,
}

pub struct ServerCustomization<'a> {
    pub server: ServerId,
    pub template: &'a (dyn TemplateInner + Send + Sync),
    pub dockerfile: Option<&'a str>,
    pub environment: &'a HashMap<String, String>,
    pub env_file: Option<&'a str>,
}

impl ServerCustomization<'_> {
    #[must_use]
    pub fn apply(&self, mut build: ServerBuildPayload) -> ServerBuildPayload {
        if self.template.supports_custom_environment() {
            for (key, value) in self.environment {
                build
                    .environment
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }

            if let Some(env_file) = self.env_file {
                build
                    .environment
                    .insert(ENV_FILE_ENVIRONMENT.to_owned(), env_file.to_owned());
            }
        }

        if let Some(dockerfile) = self.dockerfile {
            build.image = ServerBuildImage {
                default_tag: None,
                tag: None,
                parents: vec![build.image],
                args: HashMap::new(),
                dockerfile: dockerfile.to_owned(),
                base: Some(0),
            };
            build.image.tag = Some(format!("custom_{}_{}", self.server, build.image.id()));
        }

        build
    }
}

impl Server {
    #[must_use]
    pub fn customization(&self) -> ServerCustomization<'_> {
        ServerCustomization {
            server: self.id,
            template: &*self.template,
            dockerfile: self.custom_dockerfile.as_deref(),
            environment: &self.custom_environment,
            env_file: self.env_file_enabled.then_some(self.env_file_path.as_str()),
        }
    }
}

pub async fn store_template_rel(
    conn: impl Executor<'_, Database = Postgres>,
    server: ServerId,
    rel: u32,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE servers SET template_rel = $1 WHERE id = $2",
        rel.cast_signed(),
        &server
    )
    .execute(conn)
    .await?;
    Ok(())
}

#[derive(Debug)]
pub struct ServerQuery<'a> {
    pub visibility: &'a Visibility,
    pub project: Option<ProjectId>,
    pub node: Option<Uuid>,
    pub template: Option<String>,
    pub search: Option<String>,
    pub sort: Option<&'a str>,
    pub desc: bool,
}

#[derive(Debug)]
pub struct ServerListRow {
    pub id: ServerId,
    pub name: String,
    pub project: ProjectId,
    pub project_name: String,
    pub project_slug: String,
    pub template: String,
    pub node: Uuid,
    pub node_server_id: i32,
    pub group_id: Option<i32>,
    pub group_label: Option<String>,
    pub suspended: bool,
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    filter: &ServerQuery<'_>,
    page: Option<PageSplit>,
) -> Result<Vec<ServerListRow>, sqlx::Error> {
    query_as!(
        ServerListRow,
        r#"SELECT servers.id AS "id: ServerId", servers.name, servers.project AS "project: ProjectId",
                  projects.name AS project_name, projects.slug AS project_slug,
                  servers.node, servers.node_server_id, servers.group_id,
                  group_paths.label AS "group_label?",
                  servers.template, servers.suspended
           FROM servers
           JOIN projects ON projects.id = servers.project
           JOIN nodes ON nodes.id = servers.node
           LEFT JOIN group_paths ON group_paths.id = servers.group_id
           WHERE (($1 AND NOT servers.id = ANY($2::text[])) OR (NOT $1 AND servers.id = ANY($2::text[])))
             AND ($3::text IS NULL OR servers.project = $3)
             AND ($4::uuid IS NULL OR servers.node = $4)
             AND ($5::text IS NULL OR servers.template = $5)
             AND ($6::text IS NULL
                  OR servers.name ILIKE $6
                  OR servers.id ILIKE $6
                  OR servers.template ILIKE $6
                  OR nodes.display ILIKE $6
                  OR group_paths.label ILIKE $6
                  OR projects.id ILIKE $6
                  OR projects.name ILIKE $6
                  OR projects.slug ILIKE $6)
           ORDER BY
              CASE WHEN NOT $8 THEN CASE $7::text
                  WHEN 'name' THEN lower(servers.name)
                  WHEN 'template' THEN lower(servers.template)
                  WHEN 'node' THEN lower(nodes.display)
                  WHEN 'group' THEN lower(COALESCE(group_paths.label, ''))
                  WHEN 'project' THEN lower(projects.name)
              END END ASC,
              CASE WHEN $8 THEN CASE $7::text
                  WHEN 'name' THEN lower(servers.name)
                  WHEN 'template' THEN lower(servers.template)
                  WHEN 'node' THEN lower(nodes.display)
                  WHEN 'group' THEN lower(COALESCE(group_paths.label, ''))
                  WHEN 'project' THEN lower(projects.name)
              END END DESC,
              lower(servers.name),
              servers.id
           LIMIT $9 OFFSET $10"#,
        filter.visibility.all_except,
        &filter.visibility.ids,
        filter.project.as_ref().map(|project| project.as_str()),
        filter.node,
        filter.template,
        filter.search,
        filter.sort,
        filter.desc,
        page.map(PageSplit::sql_limit),
        PageSplit::sql_offset(page),
    )
    .fetch_all(executor)
    .await
}

pub async fn list_unsuspended_ids(
    executor: impl PgExecutor<'_>,
) -> Result<Vec<ServerId>, sqlx::Error> {
    query_scalar!(r#"SELECT id AS "id: ServerId" FROM servers WHERE NOT suspended"#)
        .fetch_all(executor)
        .await
}

pub async fn count(
    executor: impl PgExecutor<'_>,
    filter: &ServerQuery<'_>,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!"
           FROM servers
           JOIN projects ON projects.id = servers.project
           JOIN nodes ON nodes.id = servers.node
           LEFT JOIN group_paths ON group_paths.id = servers.group_id
           WHERE (($1 AND NOT servers.id = ANY($2::text[])) OR (NOT $1 AND servers.id = ANY($2::text[])))
             AND ($3::text IS NULL OR servers.project = $3)
             AND ($4::uuid IS NULL OR servers.node = $4)
             AND ($5::text IS NULL OR servers.template = $5)
             AND ($6::text IS NULL
                  OR servers.name ILIKE $6
                  OR servers.id ILIKE $6
                  OR servers.template ILIKE $6
                  OR nodes.display ILIKE $6
                  OR group_paths.label ILIKE $6
                  OR projects.id ILIKE $6
                  OR projects.name ILIKE $6
                  OR projects.slug ILIKE $6)"#,
        filter.visibility.all_except,
        &filter.visibility.ids,
        filter.project.as_ref().map(|project| project.as_str()),
        filter.node,
        filter.template,
        filter.search,
    )
    .fetch_one(executor)
    .await
}

#[derive(Debug, Default)]
pub struct ServerChanges {
    pub name: Option<String>,
    pub custom_dockerfile: Change<String>,
    pub suspended: Option<bool>,
    pub suspension_reason: Change<String>,
    pub internet_access: Option<bool>,
    pub auto_start: Option<bool>,
    pub backup_limit: Change<u32>,
    pub group: Change<i32>,
    pub resources: Option<ServerResources>,
}

#[derive(Debug, Default)]
pub struct ServerResources {
    pub cpu: Option<f32>,
    pub ram: Option<u32>,
    pub swap: Option<u32>,
    pub pids: Option<u32>,
    pub disk: Option<u64>,
}

pub async fn update(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    changes: ServerChanges,
) -> Result<(), sqlx::Error> {
    let resources = changes.resources.as_ref();
    query!(
        r#"UPDATE servers SET
               name = COALESCE($2, name),
               custom_dockerfile = CASE WHEN $3 THEN $4 ELSE custom_dockerfile END,
               suspended = COALESCE($5, suspended),
               suspension_reason = CASE WHEN $6 THEN $7 ELSE suspension_reason END,
               internet_access = COALESCE($8, internet_access),
               backup_limit = CASE WHEN $9 THEN $10 ELSE backup_limit END,
               group_id = CASE WHEN $11 THEN $12 ELSE group_id END,
               cpu = CASE WHEN $13 THEN $14 ELSE cpu END,
               ram = CASE WHEN $13 THEN $15 ELSE ram END,
               swap = CASE WHEN $13 THEN $16 ELSE swap END,
               disk = CASE WHEN $13 THEN $17 ELSE disk END,
               auto_start = COALESCE($18, auto_start),
               pids = CASE WHEN $13 THEN $19 ELSE pids END
           WHERE id = $1"#,
        &id,
        changes.name,
        changes.custom_dockerfile.is_set(),
        changes.custom_dockerfile.value(),
        changes.suspended,
        changes.suspension_reason.is_set(),
        changes.suspension_reason.value(),
        changes.internet_access,
        changes.backup_limit.is_set(),
        changes.backup_limit.value().map(u32::cast_signed),
        changes.group.is_set(),
        changes.group.value(),
        resources.is_some(),
        resources.and_then(|resources| resources.cpu),
        resources
            .and_then(|resources| resources.ram)
            .map(u32::cast_signed),
        resources
            .and_then(|resources| resources.swap)
            .map(u32::cast_signed),
        resources
            .and_then(|resources| resources.disk)
            .map(u64::cast_signed),
        changes.auto_start,
        resources
            .and_then(|resources| resources.pids)
            .map(u32::cast_signed),
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_startup(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    environment: &HashMap<String, String>,
    env_file_enabled: bool,
    env_file_path: &str,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE servers SET custom_environment = $1, env_file_enabled = $2, env_file_path = $3
         WHERE id = $4",
        sqlx::types::Json(environment) as _,
        env_file_enabled,
        env_file_path,
        &id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_template_extra(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    extra: &Value,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE servers SET template_extra = $1 WHERE id = $2",
        extra,
        &id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: ServerId) -> Result<(), sqlx::Error> {
    query!("DELETE FROM servers WHERE id = $1", &id)
        .execute(executor)
        .await?;
    Ok(())
}

pub async fn set_template(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    template: &str,
    extra: &Value,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE servers SET template = $1, template_extra = $2, custom_dockerfile = NULL WHERE id = $3",
        template,
        extra,
        &id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn lock_project(
    executor: impl PgExecutor<'_>,
    id: ServerId,
) -> Result<Option<ProjectId>, sqlx::Error> {
    query_scalar!(
        r#"SELECT project AS "project: ProjectId" FROM servers WHERE id = $1 FOR UPDATE"#,
        &id
    )
    .fetch_optional(executor)
    .await
}

pub async fn set_project(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    project: ProjectId,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE servers SET project = $1 WHERE id = $2",
        &project,
        &id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn has_routes_outside(
    executor: impl PgExecutor<'_>,
    id: ServerId,
    project: ProjectId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1
               FROM routes
               JOIN route_domains ON route_domains.id = routes.domain
               WHERE routes.server = $1
                 AND (
                     (route_domains.project IS NOT NULL AND route_domains.project <> $2)
                     OR (
                         route_domains.project IS NULL
                         AND route_domains.private
                         AND NOT EXISTS (
                             SELECT 1 FROM route_domain_projects
                             WHERE route_domain_projects.domain = routes.domain
                               AND route_domain_projects.project = $2
                         )
                     )
                 )
           ) AS "exists!""#,
        &id,
        &project
    )
    .fetch_one(executor)
    .await
}

pub struct ServerLabel {
    pub name: String,
    pub project: ProjectId,
}

pub async fn label(
    executor: impl PgExecutor<'_>,
    id: ServerId,
) -> Result<Option<ServerLabel>, sqlx::Error> {
    query_as!(
        ServerLabel,
        r#"SELECT name, project AS "project: ProjectId" FROM servers WHERE id = $1"#,
        &id
    )
    .fetch_optional(executor)
    .await
}

pub async fn template_counts(
    executor: impl PgExecutor<'_>,
) -> Result<HashMap<String, i64>, sqlx::Error> {
    Ok(
        query!(r#"SELECT template, COUNT(*) AS "servers!" FROM servers GROUP BY template"#)
            .fetch_all(executor)
            .await?
            .into_iter()
            .map(|row| (row.template, row.servers))
            .collect(),
    )
}

pub struct ServerOnNode {
    pub id: ServerId,
    pub name: String,
    pub node_server_id: i32,
}

pub async fn list_on_node(
    executor: impl PgExecutor<'_>,
    node: Uuid,
) -> Result<Vec<ServerOnNode>, sqlx::Error> {
    query_as!(
        ServerOnNode,
        r#"SELECT id AS "id: ServerId", name, node_server_id
         FROM servers
         WHERE node = $1
         ORDER BY node_server_id"#,
        node
    )
    .fetch_all(executor)
    .await
}
