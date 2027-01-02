use crate::auth::effective::Visibility;
use crate::auth::permissions::Grant;
use crate::define_id;
use crate::utils::PageSplit;
use chrono::{DateTime, Utc};
use sqlx::{PgExecutor, query, query_as, query_scalar};

define_id!(ProjectId);

#[derive(Debug)]
pub struct Project {
    pub id: ProjectId,
    pub slug: String,
    pub name: String,
    pub logo_url: Option<String>,
    pub owner: i32,
    pub owner_username: String,
    pub server_count: i64,
}

#[derive(Debug)]
pub struct ProjectQuery<'a> {
    pub visibility: &'a Visibility,
    pub search: Option<String>,
    pub sort: &'a str,
    pub desc: bool,
}

#[derive(Debug)]
pub struct Member {
    pub id: i32,
    pub username: String,
    pub email: String,
    pub avatar_url: Option<String>,
    pub permissions: Grant,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
pub struct ProjectChanges {
    pub slug: Option<String>,
    pub name: Option<String>,
    pub owner: Option<i32>,
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    filter: &ProjectQuery<'_>,
    page: Option<PageSplit>,
) -> Result<Vec<Project>, sqlx::Error> {
    query_as!(
        Project,
        r#"SELECT
            projects.id AS "id: ProjectId",
            projects.slug,
            projects.name,
            projects.logo_url,
            projects.owner,
            users.username AS owner_username,
            (SELECT COUNT(*) FROM servers WHERE servers.project = projects.id) AS "server_count!"
         FROM projects
         JOIN users ON users.id = projects.owner
         WHERE (($1 AND NOT projects.id = ANY($2::text[])) OR (NOT $1 AND projects.id = ANY($2::text[])))
           AND ($3::text IS NULL
                OR projects.name ILIKE $3
                OR projects.slug ILIKE $3
                OR projects.id ILIKE $3
                OR users.username ILIKE $3)
         ORDER BY
            CASE WHEN NOT $5 THEN CASE $4::text
                WHEN 'name' THEN lower(projects.name)
                WHEN 'owner' THEN lower(users.username)
                WHEN 'slug' THEN lower(projects.slug)
            END END ASC,
            CASE WHEN $5 THEN CASE $4::text
                WHEN 'name' THEN lower(projects.name)
                WHEN 'owner' THEN lower(users.username)
                WHEN 'slug' THEN lower(projects.slug)
            END END DESC,
            CASE WHEN $4::text = 'servers' AND NOT $5
                THEN (SELECT COUNT(*) FROM servers WHERE servers.project = projects.id)
            END ASC,
            CASE WHEN $4::text = 'servers' AND $5
                THEN (SELECT COUNT(*) FROM servers WHERE servers.project = projects.id)
            END DESC,
            projects.slug
         LIMIT $6 OFFSET $7"#,
        filter.visibility.all_except,
        &filter.visibility.ids,
        filter.search,
        filter.sort,
        filter.desc,
        page.map(PageSplit::sql_limit),
        PageSplit::sql_offset(page),
    )
    .fetch_all(executor)
    .await
}

pub async fn count(
    executor: impl PgExecutor<'_>,
    filter: &ProjectQuery<'_>,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!"
         FROM projects
         JOIN users ON users.id = projects.owner
         WHERE (($1 AND NOT projects.id = ANY($2::text[])) OR (NOT $1 AND projects.id = ANY($2::text[])))
           AND ($3::text IS NULL
                OR projects.name ILIKE $3
                OR projects.slug ILIKE $3
                OR projects.id ILIKE $3
                OR users.username ILIKE $3)"#,
        filter.visibility.all_except,
        &filter.visibility.ids,
        filter.search,
    )
    .fetch_one(executor)
    .await
}

pub async fn find(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
) -> Result<Option<Project>, sqlx::Error> {
    query_as!(
        Project,
        r#"SELECT
            projects.id AS "id: ProjectId",
            projects.slug,
            projects.name,
            projects.logo_url,
            projects.owner,
            users.username AS owner_username,
            (SELECT COUNT(*) FROM servers WHERE servers.project = projects.id) AS "server_count!"
         FROM projects
         JOIN users ON users.id = projects.owner
         WHERE projects.id = $1"#,
        &id
    )
    .fetch_optional(executor)
    .await
}

pub async fn exists(executor: impl PgExecutor<'_>, id: ProjectId) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1) AS "exists!""#,
        &id
    )
    .fetch_one(executor)
    .await
}

pub async fn slug_taken(executor: impl PgExecutor<'_>, slug: &str) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM projects WHERE slug = $1) AS "taken!""#,
        slug
    )
    .fetch_one(executor)
    .await
}

pub async fn owner(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
) -> Result<Option<i32>, sqlx::Error> {
    query_scalar!("SELECT owner FROM projects WHERE id = $1", &id)
        .fetch_optional(executor)
        .await
}

pub async fn insert(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    slug: &str,
    name: &str,
    owner: i32,
) -> Result<(), sqlx::Error> {
    query!(
        "INSERT INTO projects (id, slug, name, owner) VALUES ($1, $2, $3, $4)",
        &id,
        slug,
        name,
        owner
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn update(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    changes: ProjectChanges,
) -> Result<bool, sqlx::Error> {
    let result = query!(
        "UPDATE projects
         SET slug = COALESCE($1, slug),
             name = COALESCE($2, name),
             owner = COALESCE($3, owner)
         WHERE id = $4",
        changes.slug,
        changes.name,
        changes.owner,
        &id
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
) -> Result<Option<Option<String>>, sqlx::Error> {
    query_scalar!("DELETE FROM projects WHERE id = $1 RETURNING logo_url", &id)
        .fetch_optional(executor)
        .await
}

pub async fn replace_logo(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    logo_url: Option<&str>,
) -> Result<Option<Option<String>>, sqlx::Error> {
    query_scalar!(
        r#"UPDATE projects SET logo_url = $1 WHERE id = $2
         RETURNING (SELECT logo_url FROM projects WHERE id = $2) AS "previous""#,
        logo_url,
        &id
    )
    .fetch_optional(executor)
    .await
}

pub async fn owner_member(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
) -> Result<Member, sqlx::Error> {
    let owner = query!(
        "SELECT users.id, users.username, users.email, users.avatar_url
         FROM projects
         JOIN users ON users.id = projects.owner
         WHERE projects.id = $1",
        &id
    )
    .fetch_one(executor)
    .await?;

    Ok(Member {
        id: owner.id,
        username: owner.username,
        email: owner.email,
        avatar_url: owner.avatar_url,
        permissions: Grant::OWNER,
        expires_at: None,
    })
}

pub async fn members(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
) -> Result<Vec<Member>, sqlx::Error> {
    let members = query!(
        r#"SELECT
            users.id,
            users.username,
            users.email,
            users.avatar_url,
            project_users.project_permissions,
            project_users.server_permissions,
            project_users.database_permissions,
            project_users.expires_at
         FROM project_users
         JOIN users ON users.id = project_users."user"
         JOIN projects ON projects.id = project_users.project
         WHERE project_users.project = $1
           AND project_users."user" != projects.owner
           AND (project_users.expires_at IS NULL OR project_users.expires_at > now())"#,
        &id,
    )
    .fetch_all(executor)
    .await?;

    Ok(members
        .into_iter()
        .map(|member| Member {
            id: member.id,
            username: member.username,
            email: member.email,
            avatar_url: member.avatar_url,
            permissions: Grant::member(
                member.project_permissions,
                member.server_permissions,
                member.database_permissions,
            ),
            expires_at: member.expires_at,
        })
        .collect())
}

pub async fn member_grant(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    user: i32,
) -> Result<Grant, sqlx::Error> {
    let grant = query!(
        r#"SELECT project_permissions, server_permissions, database_permissions
         FROM project_users
         WHERE project = $1 AND "user" = $2"#,
        &id,
        user
    )
    .fetch_optional(executor)
    .await?;

    Ok(grant.map_or_default(|grant| {
        Grant::member(
            grant.project_permissions,
            grant.server_permissions,
            grant.database_permissions,
        )
    }))
}

pub async fn member_expiry(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    user: i32,
) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
    Ok(query_scalar!(
        r#"SELECT expires_at FROM project_users WHERE project = $1 AND "user" = $2"#,
        &id,
        user
    )
    .fetch_optional(executor)
    .await?
    .flatten())
}

pub async fn set_member(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    user: i32,
    permissions: Grant,
    expires_at: Option<DateTime<Utc>>,
) -> Result<(), sqlx::Error> {
    query!(
        r#"INSERT INTO project_users
            ("user", project, project_permissions, server_permissions, database_permissions, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT ("user", project) DO UPDATE SET
            project_permissions = EXCLUDED.project_permissions,
            server_permissions = EXCLUDED.server_permissions,
            database_permissions = EXCLUDED.database_permissions,
            expires_at = EXCLUDED.expires_at"#,
        user,
        &id,
        permissions.project.bits(),
        permissions.server.bits(),
        permissions.database.bits(),
        expires_at
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn remove_member(
    executor: impl PgExecutor<'_>,
    id: ProjectId,
    user: i32,
) -> Result<(), sqlx::Error> {
    query!(
        r#"DELETE FROM project_users WHERE project = $1 AND "user" = $2"#,
        &id,
        user
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn lock(executor: impl PgExecutor<'_>, id: ProjectId) -> Result<bool, sqlx::Error> {
    Ok(
        query_scalar!("SELECT id FROM projects WHERE id = $1 FOR UPDATE", &id)
            .fetch_optional(executor)
            .await?
            .is_some(),
    )
}
