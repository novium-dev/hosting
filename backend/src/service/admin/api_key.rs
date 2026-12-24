use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, Grant};
use crate::db::api_key::{self, ApiKeyFilter};
use crate::service::admin::api_key::api_key_admin_service_error::{
    DeleteAnyApiKeyError, ListAllApiKeysError, UpdateAnyApiKeyError,
};
use crate::service::api_key::{ApiKeyInfo, variable_path_api_key_id};
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::*;
use crate::utils::name::display_name;
use crate::utils::{PageSplit, Paged};
use zelus::service;

#[service(path = "/admin/api-key", tag = "api_key", no_sdk)]
pub(crate) impl ApiKeyAdminService for Backend {
    /// Lists every API key on this instance.
    ///
    /// Tokens are never included — a key's token exists in the clear only once,
    /// when it is created.
    ///
    /// # Permissions
    /// Requires `AdminPermissions::API_KEYS_VIEW`.
    #[route("", method = GET, raw)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_all_api_keys(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
    ) -> Result<Paged<ApiKeyInfo>, _> {
        auth.require::<_, _, ListAllApiKeysError>((), AdminPermissions::API_KEYS_VIEW)?;

        let filter = ApiKeyFilter::default();
        let keys = api_key::list(&*self.database, &filter, page).await?;
        let total = if page.is_some() {
            api_key::count(&*self.database, &filter).await?
        } else {
            i64::try_from(keys.len()).unwrap_or(i64::MAX)
        };
        let keys = keys.into_iter().map(ApiKeyInfo::from).collect();
        Ok(Paged::from_total(page, total, keys))
    }

    /// Renames any API key on this instance or changes its permissions.
    ///
    /// The scope (project or instance-wide) is fixed at creation.
    ///
    /// # Permissions
    /// Requires `AdminPermissions::API_KEYS_MANAGE`. Both the key's current
    /// permissions and the new ones may never exceed your own.
    #[route("/{api_key_id}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], api_key::{not_found, permissions_exceeded}, input::name_invalid)]
    async fn update_any_api_key(
        &self,
        #[special] auth: Authentication,
        api_key_id: i32,
        name: Option<String>,
        permissions: Option<Grant>,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateAnyApiKeyError>((), AdminPermissions::API_KEYS_MANAGE)?;
        let access = auth
            .access()
            .ok_or_else(<UpdateAnyApiKeyError as FromAuthPermissionDenied>::from)?;

        let key = api_key::find_access(&*self.database, api_key_id)
            .await?
            .ok_or(UpdateAnyApiKeyError::ApiKeyNotFound)?;
        let name = name
            .map(|name| display_name(&name).ok_or(UpdateAnyApiKeyError::InputNameInvalid))
            .transpose()?;

        if !access.ceiling(key.project).contains(key.permissions) {
            return Err(UpdateAnyApiKeyError::AuthPermissionDenied);
        }

        let permissions = permissions
            .map(|permissions| {
                access
                    .grantable(key.project, permissions)
                    .ok_or(UpdateAnyApiKeyError::ApiKeyPermissionsExceeded)
            })
            .transpose()?;

        api_key::update(&*self.database, api_key_id, name.as_deref(), permissions).await?;
        Ok(())
    }

    /// Deletes any API key on this instance, revoking it immediately.
    ///
    /// # Permissions
    /// Requires `AdminPermissions::API_KEYS_MANAGE`.
    #[route("/{api_key_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], api_key::not_found)]
    async fn delete_any_api_key(
        &self,
        #[special] auth: Authentication,
        api_key_id: i32,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteAnyApiKeyError>((), AdminPermissions::API_KEYS_MANAGE)?;
        if api_key::delete(&*self.database, api_key_id).await? {
            Ok(())
        } else {
            Err(DeleteAnyApiKeyError::ApiKeyNotFound)
        }
    }
}
