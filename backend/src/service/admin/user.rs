use crate::Backend;
use crate::auth::Authentication;
use crate::auth::api_key::ApiKeyAuthentication;
use crate::auth::permissions::{AdminPermissions, Grant, Role};
use crate::auth::user::{USERNAME_MAX_LENGTH, normalize_email};
use crate::db::project::ProjectId;
use crate::db::user::{self, NewUser, User, UserChanges, UserQuery};
use crate::service::admin::user::user_admin_service_error::{
    CreateUserError, DeleteUserError, GetUserError, ListUserProjectsError, ListUsersError,
    UpdateUserError,
};
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::*;
use crate::utils::{PageSplit, Paged, SortOrder, search_pattern};
use serde::{Deserialize, Serialize};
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

impl From<User> for AdminUserInfo {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            username: user.username,
            avatar_url: user.avatar_url.unwrap_or_default(),
            auth_id: user.auth_id,
            role: user.role,
            email: user.email,
            first_name: user.first_name,
            last_name: user.last_name,
        }
    }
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
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_VIEW`].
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

        let filter = UserQuery {
            search: search_pattern(search),
            role,
            sort: sort.map(UserSort::as_str),
            desc: order.unwrap_or_default().is_desc(),
        };

        let users = user::list(&*self.database, &filter, page)
            .await?
            .into_iter()
            .map(AdminUserInfo::from)
            .collect::<Vec<_>>();

        let total = if page.is_some() {
            user::count(&*self.database, &filter).await?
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

        Ok(NewUser {
            username,
            auth_id: &user.auth_id,
            role: Role::User,
            email: &email,
            first_name: user.first_name.as_deref(),
            last_name: user.last_name.as_deref(),
        }
        .insert(&*self.database)
        .await?)
    }

    /// Shows a user.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_VIEW`].
    #[route("/{user_id}", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], user::not_found <- [sql:not_found])]
    async fn get_user(
        &self,
        #[special] auth: Authentication,
        user_id: i32,
    ) -> Result<AdminUserInfo, _> {
        auth.require::<_, _, GetUserError>((), AdminPermissions::USER_VIEW)?;

        user::find(&*self.database, user_id)
            .await?
            .map(AdminUserInfo::from)
            .ok_or(GetUserError::UserNotFound)
    }

    /// Lists the projects a user owns or is a member of.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_VIEW`].
    #[route("/{user_id}/projects", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_user_projects(
        &self,
        #[special] auth: Authentication,
        user_id: i32,
    ) -> Result<Vec<AdminUserProjectInfo>, _> {
        auth.require::<_, _, ListUserProjectsError>((), AdminPermissions::USER_VIEW)?;

        Ok(user::projects(&*self.database, user_id)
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

        let mut tx = self.database.begin().await?;
        let current = user::role(&mut *tx, user_id)
            .await?
            .ok_or(UpdateUserError::UserNotFound)?;
        ensure_role_grantable::<UpdateUserError>(own, current)?;

        let role = role
            .map(|role| Role::try_from(role).map_err(|()| UpdateUserError::DbFailure))
            .transpose()?;
        if let Some(role) = role {
            ensure_role_grantable::<UpdateUserError>(own, role as i32)?;
        }

        UserChanges {
            username,
            auth_id,
            role,
            email: email.as_deref().map(normalize_email),
        }
        .update(&mut *tx, user_id)
        .await?;
        tx.commit().await?;

        Ok(())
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

        let role = user::role(&*self.database, user_id)
            .await?
            .ok_or(DeleteUserError::UserNotFound)?;
        ensure_role_grantable::<DeleteUserError>(
            auth.permissions::<AdminPermissions, _>(()),
            role,
        )?;

        user::delete(&*self.database, user_id)
            .await?
            .then_some(())
            .ok_or(DeleteUserError::UserNotFound)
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
