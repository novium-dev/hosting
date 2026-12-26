use crate::auth::permissions::Role;
use crate::db::project::ProjectId;
use crate::utils::PageSplit;
use chrono::{DateTime, Utc};
use sqlx::{PgExecutor, query, query_as, query_scalar};
use uuid::Uuid;

pub async fn exists(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE id = $1) AS "exists!""#,
        id
    )
    .fetch_one(executor)
    .await
}

pub async fn id_by_email(
    executor: impl PgExecutor<'_>,
    email: &str,
) -> Result<Option<i32>, sqlx::Error> {
    query_scalar!("SELECT id FROM users WHERE email = $1", email)
        .fetch_optional(executor)
        .await
}

pub struct User {
    pub id: i32,
    pub username: String,
    pub auth_id: String,
    pub role: i32,
    pub email: String,
    pub avatar_url: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
}

pub struct UserQuery<'a> {
    pub search: Option<String>,
    pub role: Option<i32>,
    pub sort: Option<&'a str>,
    pub desc: bool,
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    filter: &UserQuery<'_>,
    page: Option<PageSplit>,
) -> Result<Vec<User>, sqlx::Error> {
    query_as!(
        User,
        r#"SELECT id, username, auth_id, role AS "role: i32", email, avatar_url, first_name, last_name
         FROM users
         WHERE ($1::int IS NULL OR role = $1)
           AND ($2::text IS NULL
                OR username ILIKE $2
                OR email ILIKE $2
                OR id::text ILIKE $2)
         ORDER BY
            CASE WHEN NOT $4 THEN CASE $3::text
                WHEN 'username' THEN lower(username)
                WHEN 'email' THEN lower(email)
            END END ASC,
            CASE WHEN $4 THEN CASE $3::text
                WHEN 'username' THEN lower(username)
                WHEN 'email' THEN lower(email)
            END END DESC,
            CASE WHEN $3::text = 'role' AND NOT $4 THEN role END ASC,
            CASE WHEN $3::text = 'role' AND $4 THEN role END DESC,
            id
         LIMIT $5 OFFSET $6"#,
        filter.role,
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
    filter: &UserQuery<'_>,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!"
         FROM users
         WHERE ($1::int IS NULL OR role = $1)
           AND ($2::text IS NULL
                OR username ILIKE $2
                OR email ILIKE $2
                OR id::text ILIKE $2)"#,
        filter.role,
        filter.search,
    )
    .fetch_one(executor)
    .await
}

pub async fn find(executor: impl PgExecutor<'_>, id: i32) -> Result<Option<User>, sqlx::Error> {
    query_as!(
        User,
        r#"SELECT id, username, auth_id, role AS "role: i32", email, avatar_url, first_name, last_name
         FROM users
         WHERE id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await
}

pub async fn role(executor: impl PgExecutor<'_>, id: i32) -> Result<Option<i32>, sqlx::Error> {
    query_scalar!("SELECT role FROM users WHERE id = $1", id)
        .fetch_optional(executor)
        .await
}

pub struct NewUser<'a> {
    pub username: &'a str,
    pub auth_id: &'a str,
    pub role: Role,
    pub email: &'a str,
    pub first_name: Option<&'a str>,
    pub last_name: Option<&'a str>,
}

impl NewUser<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<i32, sqlx::Error> {
        query_scalar!(
            "INSERT INTO users (username, auth_id, role, email, first_name, last_name)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING id",
            self.username,
            self.auth_id,
            self.role as i32,
            self.email,
            self.first_name,
            self.last_name
        )
        .fetch_one(executor)
        .await
    }
}

pub async fn upsert_dev(executor: impl PgExecutor<'_>, id: i32) -> Result<(), sqlx::Error> {
    query!(
        "INSERT INTO users
                (id, username, auth_id, role, email)
            VALUES
                ($1, 'dev', 'dev', $2, 'dev@example.com')
            ON CONFLICT (id) DO UPDATE SET auth_id = EXCLUDED.auth_id",
        id,
        Role::Admin as i32
    )
    .execute(executor)
    .await?;
    Ok(())
}

#[derive(Default)]
pub struct UserChanges {
    pub username: Option<String>,
    pub auth_id: Option<String>,
    pub role: Option<Role>,
    pub email: Option<String>,
}

impl UserChanges {
    pub async fn update(
        &self,
        executor: impl PgExecutor<'_>,
        id: i32,
    ) -> Result<bool, sqlx::Error> {
        let updated = query!(
            "UPDATE users SET
                 username = COALESCE($2, username),
                 auth_id = COALESCE($3, auth_id),
                 role = COALESCE($4, role),
                 email = COALESCE($5, email)
             WHERE id = $1",
            id,
            self.username,
            self.auth_id,
            self.role.map(|role| role as i32),
            self.email
        )
        .execute(executor)
        .await?;
        Ok(updated.rows_affected() > 0)
    }
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    let deleted = query!("DELETE FROM users WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(deleted.rows_affected() > 0)
}

pub async fn set_daemon_password(
    executor: impl PgExecutor<'_>,
    id: i32,
    hash: &str,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE users SET daemon_password = $1 WHERE id = $2",
        hash,
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub struct UserProject {
    pub id: ProjectId,
    pub slug: String,
    pub name: String,
    pub owner: bool,
    pub project_permissions: i64,
    pub server_permissions: i64,
    pub database_permissions: i64,
    pub server_count: i64,
}

pub async fn projects(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Vec<UserProject>, sqlx::Error> {
    query_as!(
        UserProject,
        r#"SELECT
            projects.id AS "id: ProjectId",
            projects.slug,
            projects.name,
            (projects.owner = $1) AS "owner!",
            COALESCE(project_users.project_permissions, 0) AS "project_permissions!",
            COALESCE(project_users.server_permissions, 0) AS "server_permissions!",
            COALESCE(project_users.database_permissions, 0) AS "database_permissions!",
            (SELECT COUNT(*) FROM servers WHERE servers.project = projects.id) AS "server_count!"
         FROM projects
         LEFT JOIN project_users
            ON project_users.project = projects.id
            AND project_users."user" = $1
            AND (project_users.expires_at IS NULL OR project_users.expires_at > now())
         WHERE projects.owner = $1 OR project_users."user" IS NOT NULL
         ORDER BY projects.slug"#,
        id
    )
    .fetch_all(executor)
    .await
}

pub struct SshKey {
    pub id: i32,
    pub name: String,
    pub public_key: String,
}

pub async fn ssh_keys(
    executor: impl PgExecutor<'_>,
    user: i32,
) -> Result<Vec<SshKey>, sqlx::Error> {
    query_as!(
        SshKey,
        r#"SELECT id, name, public_key FROM user_ssh_keys WHERE "user" = $1 ORDER BY id"#,
        user
    )
    .fetch_all(executor)
    .await
}

pub struct NewSshKey<'a> {
    pub user: i32,
    pub name: &'a str,
    pub public_key: &'a str,
    pub fingerprint: &'a str,
}

impl NewSshKey<'_> {
    pub async fn upsert(&self, executor: impl PgExecutor<'_>) -> Result<i32, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO user_ssh_keys ("user", name, public_key, fingerprint_sha512)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT ("user", fingerprint_sha512) DO UPDATE SET
                name = EXCLUDED.name,
                public_key = EXCLUDED.public_key
             RETURNING id"#,
            self.user,
            self.name,
            self.public_key,
            self.fingerprint
        )
        .fetch_one(executor)
        .await
    }
}

pub async fn delete_ssh_key(
    executor: impl PgExecutor<'_>,
    user: i32,
    id: i32,
) -> Result<bool, sqlx::Error> {
    let deleted = query!(
        r#"DELETE FROM user_ssh_keys WHERE id = $1 AND "user" = $2"#,
        id,
        user
    )
    .execute(executor)
    .await?;
    Ok(deleted.rows_affected() > 0)
}

pub struct Session {
    pub id: Uuid,
    pub user_agent: Option<String>,
    pub ip_address: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub async fn sessions(
    executor: impl PgExecutor<'_>,
    user: i32,
) -> Result<Vec<Session>, sqlx::Error> {
    query_as!(
        Session,
        r#"SELECT id, user_agent, ip_address, created_at, last_used, expires_at
         FROM sessions
         WHERE "user" = $1 AND expires_at > now()
         ORDER BY last_used DESC"#,
        user
    )
    .fetch_all(executor)
    .await
}

pub struct UserAccess {
    pub id: i32,
    pub role: i32,
}

pub async fn find_by_ssh_key(
    executor: impl PgExecutor<'_>,
    username: &str,
    fingerprint_sha512: &str,
) -> Result<Option<UserAccess>, sqlx::Error> {
    query_as!(
        UserAccess,
        r#"SELECT DISTINCT users.id, users.role
         FROM users
         JOIN user_ssh_keys ON user_ssh_keys."user" = users.id
         WHERE users.username = $1
           AND user_ssh_keys.fingerprint_sha512 = $2
         LIMIT 1"#,
        username,
        fingerprint_sha512
    )
    .fetch_optional(executor)
    .await
}

pub async fn find_by_daemon_password(
    executor: impl PgExecutor<'_>,
    username: &str,
    hash: &str,
) -> Result<Option<UserAccess>, sqlx::Error> {
    query_as!(
        UserAccess,
        "SELECT id, role
         FROM users
         WHERE username = $1
           AND daemon_password = $2
         LIMIT 1",
        username,
        hash
    )
    .fetch_optional(executor)
    .await
}
