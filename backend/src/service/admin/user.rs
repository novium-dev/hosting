use crate::Backend;
use crate::auth::Authentication;
use crate::auth::api_key::ApiKeyAuthentication;
use crate::auth::permissions::{AdminPermissions, Grant, Role};
use crate::auth::user::{USERNAME_MAX_LENGTH, normalize_email};
use crate::db::project::ProjectId;
use crate::service::admin::user::user_admin_service_error::{
    CreateUserError, DeleteUserError, GetUserError, ListUserProjectsError, ListUsersError,
    UpdateUserError,
};
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::*;
use crate::utils::{PageSplit, Paged, SortOrder, search_pattern};
use serde::{Deserialize, Serialize};
use sqlx::{Connection as _, query, query_scalar};
use zelus::{define_query_variable, service};

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct AdminUserInfo {
    pub(crate) id: i32,
    pub(crate) username: String,
    pub(crate) auth_id: String,
    pub(crate) role: i32,
    pub(crate) email: String,
    pub(crate) avatar_url: String,
    pub(crate) first_name: Option<String>,
    pub(crate) last_name: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateUserPayload {
    pub(crate) username: String,
    pub(crate) auth_id: String,
    pub(crate) email: String,
    pub(crate) first_name: Option<String>,
    pub(crate) last_name: Option<String>,
}

const AUTH_ID_MAX_LENGTH: usize = 255;
const EMAIL_MAX_LENGTH: usize = 255;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct AdminUserProjectInfo {
    pub(crate) id: ProjectId,
    pub(crate) slug: String,
    pub(crate) name: String,
    pub(crate) owner: bool,
    pub(crate) permissions: Grant,
    pub(crate) server_count: i64,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UserSort {
    Username,
    Email,
    Role,
}

impl UserSort {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Email => "email",
            Self::Role => "role",
        }
    }
}

define_query_variable!(role "Only include users with this role (0 user, 1 moderator, 2 admin)");

#[service(path = "/admin/user", tag = "user", no_sdk)]
pub(crate) impl UserAdminService for Backend {
    /// Lists all users.
    #[route("", method = GET, raw, query = [search, role, sort, order])]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_users(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
        search: Option<String>,
        role: Option<i32>,
        sort: Option<UserSort>,
        order: Option<SortOrder>,
    ) -> Result<Paged<AdminUserInfo>, _> {
        auth.require::<_, _, ListUsersError>((), AdminPermissions::USER_VIEW)?;

        let search = search_pattern(search);
        let sort = sort.map(UserSort::as_str);
        let desc = order.unwrap_or_default().is_desc();

        let users = query!(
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
            role,
            search,
            sort,
            desc,
            page.map(PageSplit::sql_limit),
            PageSplit::sql_offset(page),
        )
        .fetch_all(&*self.database)
        .await?
        .into_iter()
        .map(|user| AdminUserInfo {
            id: user.id,
            username: user.username,
            avatar_url: user.avatar_url.unwrap_or_default(),
            auth_id: user.auth_id,
            role: user.role,
            email: user.email,
            first_name: user.first_name,
            last_name: user.last_name,
        })
        .collect::<Vec<_>>();

        let total = if page.is_some() {
            query_scalar!(
                r#"SELECT COUNT(*) AS "count!"
                 FROM users
                 WHERE ($1::int IS NULL OR role = $1)
                   AND ($2::text IS NULL
                        OR username ILIKE $2
                        OR email ILIKE $2
                        OR id::text ILIKE $2)"#,
                role,
                search,
            )
            .fetch_one(&*self.database)
            .await?
        } else {
            i64::try_from(users.len()).unwrap_or(i64::MAX)
        };

        Ok(Paged::from_total(page, total, users))
    }

    /// Creates a user and returns its ID.
    ///
    /// Only available with an API key. Use it to provision accounts ahead of their first
    /// sign-in, for example to create projects and servers for them automatically. The
    /// `auth_id` must match the subject the user later signs in with, `provider:subject`
    /// for trusted tokens.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_MANAGE`].
    #[route("", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], user::{already_exists <- [sql:unique], username_invalid, email_invalid, auth_id_invalid})]
    async fn create_user(
        &self,
        #[special] auth: ApiKeyAuthentication,
        user: CreateUserPayload,
    ) -> Result<i32, _> {
        auth.require::<_, _, CreateUserError>((), AdminPermissions::USER_MANAGE)?;

        let username = user.username.trim();
        if username.is_empty() || username.chars().count() > USERNAME_MAX_LENGTH {
            return Err(CreateUserError::UserUsernameInvalid);
        }

        let email = normalize_email(&user.email);
        if !email.contains('@') || email.chars().count() > EMAIL_MAX_LENGTH {
            return Err(CreateUserError::UserEmailInvalid);
        }

        if user.auth_id.is_empty() || user.auth_id.chars().count() > AUTH_ID_MAX_LENGTH {
            return Err(CreateUserError::UserAuthIdInvalid);
        }

        Ok(query_scalar!(
            "INSERT INTO users (username, auth_id, role, email, first_name, last_name)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING id",
            username,
            user.auth_id,
            Role::User as i32,
            email,
            user.first_name,
            user.last_name
        )
        .fetch_one(&*self.database)
        .await?)
    }

    /// Shows a user.
    #[route("/{user_id}", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], user::not_found <- [sql:not_found])]
    async fn get_user(
        &self,
        #[special] auth: Authentication,
        user_id: i32,
    ) -> Result<AdminUserInfo, _> {
        auth.require::<_, _, GetUserError>((), AdminPermissions::USER_VIEW)?;

        let user = query!(
            r#"SELECT id, username, auth_id, role AS "role: i32", email, avatar_url, first_name, last_name
             FROM users
             WHERE id = $1"#,
            user_id
        )
        .fetch_one(&*self.database)
        .await?;

        Ok(AdminUserInfo {
            id: user.id,
            username: user.username,
            avatar_url: user.avatar_url.unwrap_or_default(),
            auth_id: user.auth_id,
            role: user.role,
            email: user.email,
            first_name: user.first_name,
            last_name: user.last_name,
        })
    }

    /// Lists the projects a user owns or is a member of.
    #[route("/{user_id}/projects", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_user_projects(
        &self,
        #[special] auth: Authentication,
        user_id: i32,
    ) -> Result<Vec<AdminUserProjectInfo>, _> {
        auth.require::<_, _, ListUserProjectsError>((), AdminPermissions::USER_VIEW)?;

        Ok(query!(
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
            user_id
        )
        .fetch_all(&*self.database)
        .await?
        .into_iter()
        .map(|project| AdminUserProjectInfo {
            id: project.id,
            slug: project.slug,
            name: project.name,
            owner: project.owner,
            permissions: if project.owner {
                Grant::OWNER
            } else {
                Grant::member(
                    project.project_permissions,
                    project.server_permissions,
                    project.database_permissions,
                )
            },
            server_count: project.server_count,
        })
        .collect())
    }

    /// Updates a user.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_MANAGE`]. Both the user's current role
    /// and the assigned one may never exceed your own permissions.
    #[route("/{user_id}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], user::{not_found <- [sql:not_found], email_taken <- [sql:unique]})]
    async fn update_user(
        &self,
        #[special] auth: Authentication,
        user_id: i32,
        username: Option<String>,
        auth_id: Option<String>,
        role: Option<u8>,
        email: Option<String>,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateUserError>((), AdminPermissions::USER_MANAGE)?;
        let own = auth.permissions::<AdminPermissions, _>(());

        let mut conn = self.database.acquire().await?;
        conn.transaction(|tx| {
            Box::pin(async move {
                let current = query_scalar!("SELECT role FROM users WHERE id = $1", user_id)
                    .fetch_one(&mut **tx)
                    .await?;
                ensure_role_grantable::<UpdateUserError>(own, current)?;

                if let Some(username) = username {
                    query!(
                        "UPDATE users SET username = $1 WHERE id = $2",
                        username,
                        user_id
                    )
                    .execute(&mut **tx)
                    .await?;
                }

                if let Some(auth_id) = auth_id {
                    query!(
                        "UPDATE users SET auth_id = $1 WHERE id = $2",
                        auth_id,
                        user_id
                    )
                    .execute(&mut **tx)
                    .await?;
                }

                if let Some(role) = role {
                    let role = Role::try_from(role).map_err(|()| UpdateUserError::DbFailure)?;
                    ensure_role_grantable::<UpdateUserError>(own, role as i32)?;
                    query!(
                        "UPDATE users SET role = $1 WHERE id = $2",
                        role as i32,
                        user_id
                    )
                    .execute(&mut **tx)
                    .await?;
                }

                if let Some(email) = email {
                    query!(
                        "UPDATE users SET email = $1 WHERE id = $2",
                        normalize_email(&email),
                        user_id
                    )
                    .execute(&mut **tx)
                    .await?;
                }

                Ok(())
            })
        })
        .await
    }

    /// Deletes a user if they do not own projects.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_MANAGE`]. The user's role may never
    /// exceed your own permissions.
    #[route("/{user_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], user::{not_found, owns_project <- [sql:foreign_key]})]
    async fn delete_user(&self, #[special] auth: Authentication, user_id: i32) -> Result<(), _> {
        auth.require::<_, _, DeleteUserError>((), AdminPermissions::USER_MANAGE)?;

        let role = query_scalar!("SELECT role FROM users WHERE id = $1", user_id)
            .fetch_optional(&*self.database)
            .await?
            .ok_or(DeleteUserError::UserNotFound)?;
        ensure_role_grantable::<DeleteUserError>(
            auth.permissions::<AdminPermissions, _>(()),
            role,
        )?;

        let result = query!("DELETE FROM users WHERE id = $1", user_id)
            .execute(&*self.database)
            .await?;

        if result.rows_affected() == 0 {
            return Err(DeleteUserError::UserNotFound);
        }

        Ok(())
    }
}

fn ensure_role_grantable<E: FromAuthPermissionDenied>(
    own: AdminPermissions,
    role: i32,
) -> Result<(), E> {
    let role = Role::from_db(role).unwrap_or(Role::User);

    if own.contains(role.grant().admin) {
        Ok(())
    } else {
        Err(<E as FromAuthPermissionDenied>::from())
    }
}
