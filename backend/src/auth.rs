use crate::auth::api_key::ApiKeyAuthentication;
use crate::auth::client::ClientInfo;
use crate::auth::effective::{EffectivePermissions, UserAccess, Visibility};
use crate::auth::permissions::{Resolve, Scope};
use crate::auth::user::UserAuthentication;
use crate::service::error_auth_invalid::FromAuthInvalid;
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::error_auth_unreachable::FromAuthUnreachable;
use http::request::Parts;
use utoipa::openapi::path::OperationBuilder;
use zelus::special::{FromRequestParts, OptionalFromRequestParts};
use zelus::types::DocumentedType;

pub mod api_key;
pub mod client;
pub mod csrf;
pub mod effective;
pub mod node;
pub mod oauth;
pub mod permissions;
pub mod session;
pub mod trusted_token;
pub mod user;

#[derive(Debug)]
pub enum Principal {
    User(UserAuthentication),
    ApiKey(ApiKeyAuthentication),
    TrustedToken(UserAccess),
    None,
}

#[derive(Debug)]
pub struct Authentication {
    pub principal: Principal,
    pub client: ClientInfo,
}

impl Authentication {
    pub(crate) fn access(&self) -> Option<&EffectivePermissions> {
        match self.principal {
            Principal::User(ref auth) => Some(auth),
            Principal::ApiKey(ref auth) => Some(auth),
            Principal::TrustedToken(ref auth) => Some(auth),
            Principal::None => None,
        }
    }

    pub const fn api_key_id(&self) -> Option<i32> {
        match self.principal {
            Principal::ApiKey(ref auth) => Some(auth.1),
            Principal::User(_) | Principal::TrustedToken(_) | Principal::None => None,
        }
    }

    pub fn require<P: Resolve<S>, S: Scope<E>, E: FromAuthPermissionDenied>(
        &self,
        scope: S,
        permission: P,
    ) -> Result<(), E> {
        self.access().map_or_else(
            || Err(E::from()),
            |access| access.require(scope, permission),
        )
    }

    pub fn has<P: Resolve<S>, S>(&self, scope: S, permission: P) -> bool {
        self.access()
            .is_some_and(|access| access.has(scope, permission))
    }

    pub fn permissions<P: Resolve<S>, S>(&self, scope: S) -> P {
        self.access()
            .map_or_default(|access| access.permissions(scope))
    }

    pub fn visible_projects(&self, members_only: bool) -> Visibility {
        self.access()
            .map_or_default(|access| access.visible_projects(members_only))
    }

    pub fn visible_servers(&self) -> Visibility {
        self.access()
            .map_or_default(EffectivePermissions::visible_servers)
    }

    pub const fn user_id(&self) -> Option<i32> {
        match self.principal {
            Principal::User(ref auth) => Some(auth.id),
            Principal::ApiKey(ref auth) => Some(auth.0.user),
            Principal::TrustedToken(ref auth) => Some(auth.user),
            Principal::None => None,
        }
    }
}

impl<E: From<sqlx::Error> + FromAuthInvalid + FromAuthUnreachable + Send + Sync> FromRequestParts<E>
    for Authentication
{
    async fn from_request_parts(parts: &mut Parts) -> Result<Self, E> {
        let principal = if let Some(auth) =
            <UserAuthentication as OptionalFromRequestParts<E>>::from_request_parts(parts).await?
        {
            Principal::User(auth)
        } else if let Some(auth) = trusted_token::authenticate::<E>(parts).await? {
            Principal::TrustedToken(auth)
        } else {
            <ApiKeyAuthentication as OptionalFromRequestParts<E>>::from_request_parts(parts)
                .await?
                .map_or_else(|| Principal::None, Principal::ApiKey)
        };
        let client = <ClientInfo as FromRequestParts<E>>::from_request_parts(parts).await?;
        Ok(Self { principal, client })
    }
}

impl DocumentedType for Authentication {
    fn openapi(operations: OperationBuilder) -> OperationBuilder {
        operations
            .parameter(session::session_cookie_parameter())
            .parameter(api_key::api_key_parameter())
    }
}
