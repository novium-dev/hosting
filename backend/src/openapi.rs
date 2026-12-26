use crate::Backend;
use crate::auth::Authentication;
use crate::auth::effective::EffectivePermissions;
use crate::auth::permissions::{AdminPermissions, PermissionSet as _};
use crate::service::error_auth_invalid::{self, FromAuthInvalid};
use crate::service::error_auth_unreachable::FromAuthUnreachable;
use crate::service::error_db_failure;
use axum::Json;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use utoipa::openapi::OpenApi;

const METHODS: [&str; 9] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace", "query",
];
const SCHEMA_REF_PREFIX: &str = "#/components/schemas/";
const ADMIN_PERMISSION_PREFIX: &str = "AdminPermissions::";

enum SpecAuthError {
    Invalid,
    Failure,
}

impl FromAuthInvalid for SpecAuthError {
    fn from() -> Self {
        Self::Invalid
    }
}

impl FromAuthUnreachable for SpecAuthError {
    fn from() -> Self {
        Self::Failure
    }
}

impl From<sqlx::Error> for SpecAuthError {
    fn from(_: sqlx::Error) -> Self {
        Self::Failure
    }
}

impl IntoResponse for SpecAuthError {
    fn into_response(self) -> Response {
        match self {
            Self::Invalid => error_auth_invalid::STATUSCODE.into_response(),
            Self::Failure => error_db_failure::STATUSCODE.into_response(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct ApiSpec(Arc<Value>);

impl ApiSpec {
    pub(crate) fn new(api: &OpenApi) -> Result<Self, serde_json::Error> {
        Ok(Self(Arc::new(serde_json::to_value(api)?)))
    }

    pub(crate) async fn serve(self, backend: Backend, request: Request) -> Response {
        let (mut parts, _) = request.into_parts();
        parts.extensions.insert(backend);

        match <Authentication as zelus::special::FromRequestParts<SpecAuthError>>::from_request_parts(
            &mut parts,
        )
        .await
        {
            Ok(auth) => {
                let admin = auth
                    .access()
                    .map_or_else(AdminPermissions::empty, EffectivePermissions::admin);
                Json(self.visible_to(admin)).into_response()
            }
            Err(err) => err.into_response(),
        }
    }

    fn visible_to(&self, admin: AdminPermissions) -> Value {
        let mut spec = (*self.0).clone();

        if let Some(paths) = spec.get_mut("paths").and_then(Value::as_object_mut) {
            paths.retain(|path, item| {
                let Some(item) = item.as_object_mut() else {
                    return false;
                };
                item.retain(|key, operation| {
                    !METHODS.contains(&key.as_str()) || operation_visible(path, operation, admin)
                });
                METHODS.iter().any(|method| item.contains_key(*method))
            });
        }

        prune_schemas(&mut spec);
        spec
    }
}

fn operation_visible(path: &str, operation: &Value, admin: AdminPermissions) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);

    if has_prefix(path, "/internal") {
        return false;
    }

    if !has_prefix(path, "/admin") {
        return true;
    }

    let required = operation
        .get("description")
        .and_then(Value::as_str)
        .map_or_else(AdminPermissions::empty, required_admin_permissions);

    !admin.is_empty() && admin.grants(required)
}

fn has_prefix(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn required_admin_permissions(description: &str) -> AdminPermissions {
    let Some((_, section)) = description.split_once("# Permissions") else {
        return AdminPermissions::empty();
    };

    section
        .split(ADMIN_PERMISSION_PREFIX)
        .skip(1)
        .filter_map(|rest| {
            let name = rest
                .split(|ch: char| !(ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_'))
                .next()?;
            AdminPermissions::from_name(name)
        })
        .fold(AdminPermissions::empty(), |acc, permission| {
            acc | permission
        })
}

fn prune_schemas(spec: &mut Value) {
    let mut pending = Vec::new();
    if let Some(paths) = spec.get("paths") {
        collect_refs(paths, &mut pending);
    }

    let Some(schemas) = spec
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };

    let mut reachable = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if reachable.insert(name.clone())
            && let Some(schema) = schemas.get(&name)
        {
            collect_refs(schema, &mut pending);
        }
    }

    schemas.retain(|name, _| reachable.contains(name));
}

fn collect_refs(value: &Value, refs: &mut Vec<String>) {
    match *value {
        Value::Object(ref map) => collect_object_refs(map, refs),
        Value::Array(ref items) => items.iter().for_each(|item| collect_refs(item, refs)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn collect_object_refs(map: &Map<String, Value>, refs: &mut Vec<String>) {
    for (key, value) in map {
        if key == "$ref"
            && let Some(name) = value
                .as_str()
                .and_then(|reference| reference.strip_prefix(SCHEMA_REF_PREFIX))
        {
            refs.push(name.to_owned());
        } else {
            collect_refs(value, refs);
        }
    }
}
