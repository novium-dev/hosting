use crate::auth::permissions::Grant;
use crate::db::project::ProjectId;
use crate::utils::PageSplit;
use chrono::{DateTime, Utc};
use sqlx::{PgExecutor, query, query_as, query_scalar};

#[derive(Debug)]
pub struct ApiKey {
    pub id: i32,
    pub name: String,
    pub token_prefix: String,
    pub project: Option<ProjectId>,
    pub project_slug: Option<String>,
    pub permissions: Grant,
    pub user: i32,
    pub username: String,
    pub created_at: DateTime<Utc>,
    pub last_used: Option<DateTime<Utc>>,
}

#[derive(Debug, Copy, Clone)]
pub struct ApiKeyAccess {
    pub user: i32,
    pub project: Option<ProjectId>,
    pub permissions: Grant,
}

#[derive(Debug, Default)]
pub struct ApiKeyFilter {
    pub user: Option<i32>,
    pub project: Option<ProjectId>,
}

#[derive(Debug)]
pub struct NewApiKey<'a> {
    pub name: &'a str,
    pub token_hash: &'a str,
    pub token_prefix: &'a str,
    pub user: i32,
    pub project: Option<ProjectId>,
    pub permissions: Grant,
}

struct ApiKeyRow {
    id: i32,
    name: String,
    token_prefix: String,
    project: Option<ProjectId>,
    project_slug: Option<String>,
    project_permissions: i64,
    server_permissions: i64,
    database_permissions: i64,
    admin_permissions: i64,
    user: i32,
    username: String,
    created_at: DateTime<Utc>,
    last_used: Option<DateTime<Utc>>,
}

impl From<ApiKeyRow> for ApiKey {
    fn from(row: ApiKeyRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            token_prefix: row.token_prefix,
            project: row.project,
            project_slug: row.project_slug,
            permissions: Grant::from_db(
                row.project_permissions,
                row.server_permissions,
                row.database_permissions,
                row.admin_permissions,
            ),
            user: row.user,
            username: row.username,
            created_at: row.created_at,
            last_used: row.last_used,
        }
    }
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    filter: &ApiKeyFilter,
    page: Option<PageSplit>,
) -> Result<Vec<ApiKey>, sqlx::Error> {
    let keys = query_as!(
        ApiKeyRow,
        r#"SELECT
            api_keys.id,
            api_keys.name,
            api_keys.token_prefix,
            api_keys.project AS "project: ProjectId",
            projects.slug AS "project_slug?",
            api_keys.project_permissions,
            api_keys.server_permissions,
            api_keys.database_permissions,
            api_keys.admin_permissions,
            api_keys."user",
            users.username,
            api_keys.created_at,
            api_keys.last_used
         FROM api_keys
         JOIN users ON users.id = api_keys."user"
         LEFT JOIN projects ON projects.id = api_keys.project
         WHERE ($1::int IS NULL OR api_keys."user" = $1)
           AND ($2::text IS NULL OR api_keys.project = $2)
         ORDER BY api_keys.id
         LIMIT $3 OFFSET $4"#,
        filter.user,
        filter.project.as_ref().map(|project| project.as_str()),
        page.map(PageSplit::sql_limit),
        PageSplit::sql_offset(page),
    )
    .fetch_all(executor)
    .await?;

    Ok(keys.into_iter().map(ApiKey::from).collect())
}

pub async fn count(
    executor: impl PgExecutor<'_>,
    filter: &ApiKeyFilter,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!"
         FROM api_keys
         WHERE ($1::int IS NULL OR "user" = $1)
           AND ($2::text IS NULL OR project = $2)"#,
        filter.user,
        filter.project.as_ref().map(|project| project.as_str()),
    )
    .fetch_one(executor)
    .await
}

pub async fn find_access(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Option<ApiKeyAccess>, sqlx::Error> {
    let key = query!(
        r#"SELECT
            "user",
            project AS "project: ProjectId",
            project_permissions,
            server_permissions,
            database_permissions,
            admin_permissions
         FROM api_keys
         WHERE id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await?;

    Ok(key.map(|key| ApiKeyAccess {
        user: key.user,
        project: key.project,
        permissions: Grant::from_db(
            key.project_permissions,
            key.server_permissions,
            key.database_permissions,
            key.admin_permissions,
        ),
    }))
}

pub async fn authenticate(
    executor: impl PgExecutor<'_>,
    token_hash: &str,
) -> Result<Option<(i32, ApiKeyAccess)>, sqlx::Error> {
    let key = query!(
        r#"UPDATE api_keys SET last_used = now()
         WHERE token_hash = $1
         RETURNING
            id,
            "user",
            project AS "project: ProjectId",
            project_permissions,
            server_permissions,
            database_permissions,
            admin_permissions"#,
        token_hash
    )
    .fetch_optional(executor)
    .await?;

    Ok(key.map(|key| {
        (
            key.id,
            ApiKeyAccess {
                user: key.user,
                project: key.project,
                permissions: Grant::from_db(
                    key.project_permissions,
                    key.server_permissions,
                    key.database_permissions,
                    key.admin_permissions,
                ),
            },
        )
    }))
}

pub async fn insert(executor: impl PgExecutor<'_>, key: NewApiKey<'_>) -> Result<i32, sqlx::Error> {
    query_scalar!(
        r#"INSERT INTO api_keys
            (name, token_hash, token_prefix, "user", project,
             project_permissions, server_permissions, database_permissions, admin_permissions)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING id"#,
        key.name,
        key.token_hash,
        key.token_prefix,
        key.user,
        key.project.as_ref().map(|project| project.as_str()),
        key.permissions.project.bits(),
        key.permissions.server.bits(),
        key.permissions.database.bits(),
        key.permissions.admin.bits(),
    )
    .fetch_one(executor)
    .await
}

pub async fn update(
    executor: impl PgExecutor<'_>,
    id: i32,
    name: Option<&str>,
    permissions: Option<Grant>,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE api_keys
         SET name = COALESCE($1, name),
             project_permissions = COALESCE($2, project_permissions),
             server_permissions = COALESCE($3, server_permissions),
             database_permissions = COALESCE($4, database_permissions),
             admin_permissions = COALESCE($5, admin_permissions)
         WHERE id = $6",
        name,
        permissions.map(|grant| grant.project.bits()),
        permissions.map(|grant| grant.server.bits()),
        permissions.map(|grant| grant.database.bits()),
        permissions.map(|grant| grant.admin.bits()),
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    let result = query!("DELETE FROM api_keys WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(result.rows_affected() > 0)
}
