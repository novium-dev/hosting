use crate::Backend;
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use crate::routes::{RouteHandle, RouteKind, RouteRecord};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgExecutor, query, query_as, query_scalar};
use tracing::{error, warn};

pub mod domain;

#[derive(
    Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[sqlx(type_name = "route_status", rename_all = "lowercase")]
pub enum RouteStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "active")]
    Active,
    #[serde(rename = "failed")]
    Failed,
}

#[derive(Debug, Clone)]
pub struct StoredRoute {
    pub id: i32,
    pub server: ServerId,
    pub domain: i32,
    pub domain_name: String,
    pub zone_id: Option<String>,
    pub subdomain: String,
    pub port: i32,
    pub kind: RouteKind,
    pub service: Option<String>,
    pub https: bool,
    pub status: RouteStatus,
    pub external_ids: Vec<String>,
    pub records: Value,
    pub custom: bool,
}

impl StoredRoute {
    pub fn handle(&self) -> RouteHandle<'_> {
        RouteHandle {
            kind: self.kind,
            domain: &self.domain_name,
            zone_id: self.zone_id.as_deref(),
            external_ids: &self.external_ids,
            custom: self.custom,
        }
    }
}

pub fn decode_records(records: &Value) -> Vec<RouteRecord> {
    serde_json::from_value(records.clone()).unwrap_or_else(|err| {
        warn!("Unable to decode the stored route records: {err:?}");
        Vec::new()
    })
}

pub async fn list_for_server(
    executor: impl PgExecutor<'_>,
    server: ServerId,
) -> Result<Vec<StoredRoute>, sqlx::Error> {
    query_as!(
        StoredRoute,
        r#"SELECT
            routes.id,
            routes.server AS "server: ServerId",
            routes.domain,
            route_domains.domain AS domain_name,
            route_domains.cloudflare_zone_id AS zone_id,
            (route_domains.project IS NOT NULL) AS "custom!",
            routes.subdomain,
            routes.port,
            routes.kind AS "kind: RouteKind",
            routes.service,
            routes.https,
            routes.status AS "status: RouteStatus",
            routes.external_ids,
            routes.records
           FROM routes
           JOIN route_domains ON route_domains.id = routes.domain
           WHERE routes.server = $1
           ORDER BY routes.id"#,
        &server
    )
    .fetch_all(executor)
    .await
}

pub async fn list_for_port(
    executor: impl PgExecutor<'_>,
    port: i32,
) -> Result<Vec<StoredRoute>, sqlx::Error> {
    query_as!(
        StoredRoute,
        r#"SELECT
            routes.id,
            routes.server AS "server: ServerId",
            routes.domain,
            route_domains.domain AS domain_name,
            route_domains.cloudflare_zone_id AS zone_id,
            (route_domains.project IS NOT NULL) AS "custom!",
            routes.subdomain,
            routes.port,
            routes.kind AS "kind: RouteKind",
            routes.service,
            routes.https,
            routes.status AS "status: RouteStatus",
            routes.external_ids,
            routes.records
           FROM routes
           JOIN route_domains ON route_domains.id = routes.domain
           WHERE routes.port = $1"#,
        port
    )
    .fetch_all(executor)
    .await
}

pub struct DomainRoute {
    pub id: i32,
    pub subdomain: String,
    pub port: i32,
    pub kind: RouteKind,
    pub service: Option<String>,
    pub https: bool,
    pub status: RouteStatus,
    pub external_port: i32,
    pub server: ServerId,
    pub server_name: String,
    pub project: ProjectId,
    pub project_slug: String,
    pub project_name: String,
}

pub async fn list_for_domain(
    executor: impl PgExecutor<'_>,
    domain: i32,
) -> Result<Vec<DomainRoute>, sqlx::Error> {
    query_as!(
        DomainRoute,
        r#"SELECT
            routes.id,
            routes.subdomain,
            routes.port,
            routes.kind AS "kind: RouteKind",
            routes.service,
            routes.https,
            routes.status AS "status: RouteStatus",
            lower(server_ports.external_port) AS "external_port!",
            servers.id AS "server: ServerId",
            servers.name AS server_name,
            projects.id AS "project: ProjectId",
            projects.slug AS project_slug,
            projects.name AS project_name
           FROM routes
           JOIN servers ON servers.id = routes.server
           JOIN projects ON projects.id = servers.project
           JOIN server_ports ON server_ports.id = routes.port
           WHERE routes.domain = $1
           ORDER BY routes.subdomain"#,
        domain
    )
    .fetch_all(executor)
    .await
}

pub async fn count_for_domain(
    executor: impl PgExecutor<'_>,
    domain: i32,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM routes WHERE domain = $1"#,
        domain
    )
    .fetch_one(executor)
    .await
}

pub async fn port_cooling_down(
    executor: impl PgExecutor<'_>,
    port: i32,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM route_port_cooldowns WHERE port = $1 AND expires_at > now()
           ) AS "cooling_down!""#,
        port
    )
    .fetch_one(executor)
    .await
}

pub async fn start_port_cooldown(
    executor: impl PgExecutor<'_>,
    port: i32,
    hours: i32,
) -> Result<(), sqlx::Error> {
    query!(
        r#"INSERT INTO route_port_cooldowns (port, expires_at)
           VALUES ($1, now() + make_interval(hours => $2))
           ON CONFLICT (port) DO UPDATE SET expires_at = EXCLUDED.expires_at"#,
        port,
        hours,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn lock_port(executor: impl PgExecutor<'_>, port: i32) -> Result<(), sqlx::Error> {
    query!("SELECT id FROM server_ports WHERE id = $1 FOR UPDATE", port)
        .fetch_optional(executor)
        .await?;
    Ok(())
}

pub async fn port_has_route(executor: impl PgExecutor<'_>, port: i32) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM routes WHERE port = $1) AS "exists!""#,
        port
    )
    .fetch_one(executor)
    .await
}

pub struct NewRoute<'a> {
    pub server: ServerId,
    pub domain: i32,
    pub subdomain: &'a str,
    pub port: i32,
    pub kind: RouteKind,
    pub service: Option<&'a str>,
    pub https: bool,
}

impl NewRoute<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<Option<i32>, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO routes (server, domain, subdomain, port, kind, service, https)
               VALUES ($1, $2, $3, $4, $5, $6, $7)
               ON CONFLICT DO NOTHING
               RETURNING id"#,
            &self.server,
            self.domain,
            self.subdomain,
            self.port,
            self.kind as RouteKind,
            self.service,
            self.https,
        )
        .fetch_optional(executor)
        .await
    }
}

pub async fn mark_active(
    executor: impl PgExecutor<'_>,
    id: i32,
    external_ids: &[String],
    records: &Value,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE routes SET status = $1, external_ids = $2, records = $3 WHERE id = $4",
        RouteStatus::Active as RouteStatus,
        external_ids,
        records,
        id,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<(), sqlx::Error> {
    query!("DELETE FROM routes WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(())
}

impl Backend {
    pub(crate) async fn deprovision_routes(&self, routes: &[StoredRoute]) {
        for route in routes {
            if let Err(err) = self.route_backends.delete(route.handle()).await {
                error!(
                    "Unable to remove route {} at its backend: {err:?}",
                    route.id
                );
            }
        }
    }
}

impl core::fmt::Display for crate::routes::RouteError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match *self {
            Self::Unavailable => "backend unavailable",
            Self::Rejected => "backend rejected the request",
            Self::DomainNotLinked => "domain is not linked at the backend",
            Self::ZoneNotFound => "no cloudflare zone carries this domain",
        })
    }
}
