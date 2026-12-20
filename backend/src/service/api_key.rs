use super::*;
use crate::Backend;
use crate::auth::api_key::ApiKeyToken;
use crate::auth::effective::EffectivePermissions;
use crate::auth::permissions::{AdminPermissions, Grant, ProjectPermissions};
use crate::auth::user::UserAuthentication;
use crate::db::api_key::{self, ApiKey, ApiKeyFilter, NewApiKey};
use crate::db::project::ProjectId;
use crate::service::api_key::api_key_service_error::{
    CreateApiKeyError, DeleteApiKeyError, ListProjectApiKeysError, UpdateApiKeyError,
};
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::error_project_not_found::FromProjectNotFound;
use crate::utils::name::display_name;
use serde::Serialize;
use zelus::{define_path_variable, service};

define_path_variable!(api_key_id "The API key ID");

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ApiKeyInfo {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) prefix: String,
    pub(crate) project: Option<ProjectId>,
    pub(crate) project_slug: Option<String>,
    pub(crate) permissions: Grant,
    pub(crate) user: i32,
    pub(crate) username: String,
    pub(crate) created_at: i64,
    pub(crate) last_used: Option<i64>,
}

impl From<ApiKey> for ApiKeyInfo {
    fn from(key: ApiKey) -> Self {
        Self {
            id: key.id,
            name: key.name,
            prefix: key.token_prefix,
            project: key.project,
            project_slug: key.project_slug,
            permissions: key.permissions,
            user: key.user,
            username: key.username,
            created_at: key.created_at.timestamp(),
            last_used: key.last_used.map(|last_used| last_used.timestamp()),
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct CreatedApiKey {
    pub(crate) id: i32,
    pub(crate) key: String,
}

#[service(path = "/api-key", tag = "api_key", no_sdk)]
pub(crate) impl ApiKeyService for Backend {
    /// Lists the current user's API keys.
    ///
    /// Both project-scoped and instance-wide keys are listed. Tokens are never
    /// included — only the prefix that identifies them.
    #[route("", method = GET)]
    #[error(db::failure <- [sql:*], auth::unreachable)]
    async fn list_api_keys(
        &self,
        #[special] auth: UserAuthentication,
    ) -> Result<Vec<ApiKeyInfo>, _> {
        let filter = ApiKeyFilter {
            user: Some(auth.id),
            project: None,
        };
        let keys = api_key::list(&*self.database, &filter, None).await?;
        Ok(keys.into_iter().map(ApiKeyInfo::from).collect())
    }

    /// Lists the API keys scoped to a project.
    ///
    /// # Permissions
    /// Requires `ProjectPermissions::VIEW`, which lists your own keys.
    /// Requires `ProjectPermissions::SETTINGS_MANAGE` to also see the keys
    /// other members created for this project.
    #[route("/project/{project_id}", method = GET)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found)]
    async fn list_project_api_keys(
        &self,
        #[special] auth: UserAuthentication,
        project_id: ProjectId,
    ) -> Result<Vec<ApiKeyInfo>, _> {
        auth.require::<_, _, ListProjectApiKeysError>(project_id, ProjectPermissions::VIEW)?;
        let filter = ApiKeyFilter {
            user: (!auth.has(project_id, ProjectPermissions::SETTINGS_MANAGE)).then_some(auth.id),
            project: Some(project_id),
        };
        let keys = api_key::list(&*self.database, &filter, None).await?;
        Ok(keys.into_iter().map(ApiKeyInfo::from).collect())
    }

    /// Creates an API key and returns its token.
    ///
    /// The token is shown once and only its hash is stored. A key acts as its
    /// creator: its permissions are re-derived from them on every request, so it
    /// can never do more than they can at that moment.
    ///
    /// # Permissions
    /// Requires `ProjectPermissions::VIEW` on the project a key is scoped to.
    /// Requires `AdminPermissions::API_KEYS_MANAGE` for an instance-wide
    /// key (`project` omitted).
    /// The requested permissions may never exceed your own.
    #[route("", method = PUT)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found <- [sql:foreign_key], api_key::permissions_exceeded, input::name_invalid)]
    async fn create_api_key(
        &self,
        #[special] auth: UserAuthentication,
        name: String,
        project: Option<ProjectId>,
        permissions: Grant,
    ) -> Result<CreatedApiKey, _> {
        require_key_scope::<CreateApiKeyError>(&auth, project)?;
        let permissions = auth
            .grantable(project, permissions)
            .ok_or(CreateApiKeyError::ApiKeyPermissionsExceeded)?;
        let name = display_name(&name).ok_or(CreateApiKeyError::InputNameInvalid)?;
        let token = ApiKeyToken::generate();

        let id = api_key::insert(
            &*self.database,
            NewApiKey {
                name: &name,
                token_hash: &token.hash(),
                token_prefix: &token.display_prefix(),
                user: auth.id,
                project,
                permissions,
            },
        )
        .await?;

        Ok(CreatedApiKey {
            id,
            key: token.to_string(),
        })
    }

    /// Renames an API key or changes its permissions.
    ///
    /// The scope (project or instance-wide) is fixed at creation.
    ///
    /// # Permissions
    /// The permissions may never exceed your own.
    #[route("/{api_key_id}", method = PATCH)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found, api_key::{not_found, permissions_exceeded}, input::name_invalid)]
    async fn update_api_key(
        &self,
        #[special] auth: UserAuthentication,
        api_key_id: i32,
        name: Option<String>,
        permissions: Option<Grant>,
    ) -> Result<(), _> {
        let key = api_key::find_access(&*self.database, api_key_id)
            .await?
            .filter(|key| key.user == auth.id)
            .ok_or(UpdateApiKeyError::ApiKeyNotFound)?;
        let name = name
            .map(|name| display_name(&name).ok_or(UpdateApiKeyError::InputNameInvalid))
            .transpose()?;
        let permissions = permissions
            .map(|permissions| {
                require_key_scope::<UpdateApiKeyError>(&auth, key.project)?;
                auth.grantable(key.project, permissions)
                    .ok_or(UpdateApiKeyError::ApiKeyPermissionsExceeded)
            })
            .transpose()?;

        api_key::update(&*self.database, api_key_id, name.as_deref(), permissions).await?;
        Ok(())
    }

    /// Deletes an API key, revoking it immediately.
    ///
    /// # Permissions
    /// Your own keys always. Requires `ProjectPermissions::SETTINGS_MANAGE` to
    /// revoke someone else's key in a project you administrate; instance-wide
    /// keys can only be revoked by their owner or through the admin route.
    #[route("/{api_key_id}", method = DELETE)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found, api_key::not_found)]
    async fn delete_api_key(
        &self,
        #[special] auth: UserAuthentication,
        api_key_id: i32,
    ) -> Result<(), _> {
        let key = api_key::find_access(&*self.database, api_key_id)
            .await?
            .ok_or(DeleteApiKeyError::ApiKeyNotFound)?;

        if key.user != auth.id {
            let project = key.project.ok_or(DeleteApiKeyError::ApiKeyNotFound)?;
            auth.require::<_, _, DeleteApiKeyError>(project, ProjectPermissions::SETTINGS_MANAGE)?;
        }

        if api_key::delete(&*self.database, api_key_id).await? {
            Ok(())
        } else {
            Err(DeleteApiKeyError::ApiKeyNotFound)
        }
    }
}

fn require_key_scope<E: FromAuthPermissionDenied + FromProjectNotFound>(
    access: &EffectivePermissions,
    project: Option<ProjectId>,
) -> Result<(), E> {
    project.map_or_else(
        || access.require::<_, _, E>((), AdminPermissions::API_KEYS_MANAGE),
        |project| access.require::<_, _, E>(project, ProjectPermissions::VIEW),
    )
}
