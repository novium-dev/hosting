use crate::db::Change;
use crate::db::project::ProjectId;
use chrono::{DateTime, Utc};
use database_agent_common::types::DatabaseType;
use sqlx::{PgExecutor, query, query_as, query_scalar};
use uuid::Uuid;

pub struct InstanceRow {
    pub id: Uuid,
    pub host: Uuid,
    pub kind: String,
    pub display: String,
    pub created: DateTime<Utc>,
    pub backup_limit: Option<i32>,
}

pub async fn list_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    instance: Option<Uuid>,
) -> Result<Vec<InstanceRow>, sqlx::Error> {
    query_as!(
        InstanceRow,
        r#"SELECT id, host, kind, display, created, backup_limit
           FROM database_instances
           WHERE project = $1 AND ($2::uuid IS NULL OR id = $2)
           ORDER BY created"#,
        &project,
        instance
    )
    .fetch_all(executor)
    .await
}

pub struct HostInstanceRow {
    pub id: Uuid,
    pub host: Uuid,
    pub kind: String,
    pub display: String,
    pub project: ProjectId,
    pub project_slug: String,
    pub created: DateTime<Utc>,
    pub backup_limit: Option<i32>,
}

pub async fn list_for_host(
    executor: impl PgExecutor<'_>,
    host: Uuid,
) -> Result<Vec<HostInstanceRow>, sqlx::Error> {
    query_as!(
        HostInstanceRow,
        r#"SELECT database_instances.id, database_instances.host,
               database_instances.kind, database_instances.display,
               database_instances.project AS "project: ProjectId",
               projects.slug AS project_slug, database_instances.created,
               database_instances.backup_limit
           FROM database_instances
           JOIN projects ON projects.id = database_instances.project
           WHERE database_instances.host = $1
           ORDER BY database_instances.display"#,
        host
    )
    .fetch_all(executor)
    .await
}

pub async fn oldest_of_kind(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    kind: DatabaseType,
) -> Result<Option<Uuid>, sqlx::Error> {
    query_scalar!(
        "SELECT id FROM database_instances
         WHERE project = $1 AND kind = $2
         ORDER BY created LIMIT 1",
        &project,
        kind.as_str()
    )
    .fetch_optional(executor)
    .await
}

pub async fn count_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM database_instances WHERE project = $1"#,
        &project
    )
    .fetch_one(executor)
    .await
}

pub async fn project_groups(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<Vec<i32>, sqlx::Error> {
    query_scalar!(
        r#"SELECT DISTINCT node_groups.group_id
           FROM servers
           JOIN node_groups ON node_groups.node = servers.node
           WHERE servers.project = $1"#,
        &project
    )
    .fetch_all(executor)
    .await
}

pub struct NewInstance<'a> {
    pub id: Uuid,
    pub host: Uuid,
    pub project: ProjectId,
    pub kind: DatabaseType,
    pub display: &'a str,
    pub created: DateTime<Utc>,
}

impl NewInstance<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
        query!(
            "INSERT INTO database_instances (id, host, project, kind, display, created)
             VALUES ($1, $2, $3, $4, $5, $6)",
            self.id,
            self.host,
            &self.project,
            self.kind.as_str(),
            self.display,
            self.created
        )
        .execute(executor)
        .await?;
        Ok(())
    }
}

#[derive(Default)]
pub struct InstanceChanges {
    pub display: Option<String>,
    pub backup_limit: Change<u32>,
}

impl InstanceChanges {
    pub async fn update(
        self,
        executor: impl PgExecutor<'_>,
        id: Uuid,
        host: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if self.display.is_none() && !self.backup_limit.is_set() {
            return Ok(true);
        }

        let set_backup_limit = self.backup_limit.is_set();
        let updated = query!(
            "UPDATE database_instances SET
                 display = COALESCE($3, display),
                 backup_limit = CASE WHEN $4 THEN $5 ELSE backup_limit END
             WHERE id = $1 AND host = $2",
            id,
            host,
            self.display,
            set_backup_limit,
            self.backup_limit.value().map(u32::cast_signed)
        )
        .execute(executor)
        .await?;
        Ok(updated.rows_affected() > 0)
    }
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    host: Option<Uuid>,
) -> Result<bool, sqlx::Error> {
    let deleted = query!(
        "DELETE FROM database_instances WHERE id = $1 AND ($2::uuid IS NULL OR host = $2)",
        id,
        host
    )
    .execute(executor)
    .await?;
    Ok(deleted.rows_affected() > 0)
}
