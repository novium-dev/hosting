use crate::db::server::ServerId;
use core::fmt::{Display, Formatter};
use core::ops::RangeInclusive;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, query, query_as, query_scalar};
use uuid::Uuid;

#[derive(Clone, Eq, PartialEq)]
pub struct ServerPort {
    pub host: String,
    pub name: String,
    pub protocol: NetworkProtocol,
    pub internal_port: u16,
    pub external_port: RangeInclusive<u16>,
    pub bind: Option<String>,
    pub http: bool,
}

#[derive(
    Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[sqlx(type_name = "network_protocol", rename_all = "lowercase")]
pub enum NetworkProtocol {
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "udp")]
    Udp,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, utoipa::ToSchema)]
pub struct NetworkPort {
    pub id: u32,
    pub host: String,
    pub name: String,
    pub external_port_start: u16,
    pub external_port_end: u16,
    pub internal_port: u16,
    pub protocol: NetworkProtocol,
    pub bind: Option<String>,
    pub http: bool,
}

impl NetworkPort {
    pub fn from_server_port(id: u32, port: &ServerPort) -> Self {
        Self {
            id,
            name: port.name.clone(),
            http: port.http,
            protocol: port.protocol,
            internal_port: port.internal_port,
            external_port_start: *port.external_port.start(),
            external_port_end: *port.external_port.end(),
            host: port.host.clone(),
            bind: port.bind.clone(),
        }
    }
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    server: ServerId,
) -> Result<Vec<(u32, ServerPort)>, sqlx::Error> {
    let ports = query!(
        r#"SELECT
            id,
            name,
            host,
            protocol AS "protocol: NetworkProtocol",
            bind,
            internal_port,
            http,
            lower(external_port) AS "external_port_start!",
            upper(external_port) - 1 AS "external_port_end!"
         FROM server_ports WHERE server = $1"#,
        &server
    )
    .fetch_all(executor)
    .await?;

    Ok(ports
        .into_iter()
        .map(|port| {
            (
                port.id.cast_unsigned(),
                ServerPort {
                    host: port.host,
                    http: port.http,
                    bind: Some(port.bind),
                    name: port.name,
                    protocol: port.protocol,
                    internal_port: db_port(port.internal_port),
                    external_port: db_port(port.external_port_start)
                        ..=db_port(port.external_port_end),
                },
            )
        })
        .collect())
}

#[derive(Debug)]
pub struct PortBinding {
    pub name: String,
    pub protocol: NetworkProtocol,
    pub internal_port: u16,
    pub external_port: RangeInclusive<u16>,
    pub bind: String,
}

pub async fn lock_bindings(
    executor: impl PgExecutor<'_>,
    server: ServerId,
) -> Result<Vec<PortBinding>, sqlx::Error> {
    let ports = query!(
        r#"SELECT name, internal_port, lower(external_port) AS "external_port_start!",
               upper(external_port) - 1 AS "external_port_end!",
               protocol AS "protocol: NetworkProtocol", bind
           FROM server_ports WHERE server = $1 FOR UPDATE"#,
        &server
    )
    .fetch_all(executor)
    .await?;

    Ok(ports
        .into_iter()
        .map(|port| PortBinding {
            name: port.name,
            protocol: port.protocol,
            internal_port: db_port(port.internal_port),
            external_port: db_port(port.external_port_start)..=db_port(port.external_port_end),
            bind: port.bind,
        })
        .collect())
}

#[derive(Debug)]
pub struct StoredPort {
    pub name: String,
    pub protocol: NetworkProtocol,
    pub internal_port: u16,
    pub external_port: RangeInclusive<u16>,
}

pub async fn find(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
) -> Result<Option<StoredPort>, sqlx::Error> {
    let port = query!(
        r#"SELECT name, protocol AS "protocol: NetworkProtocol", internal_port,
               lower(external_port) AS "external_port_start!",
               upper(external_port) - 1 AS "external_port_end!"
           FROM server_ports WHERE id = $1 AND server = $2"#,
        id,
        &server
    )
    .fetch_optional(executor)
    .await?;

    Ok(port.map(|port| StoredPort {
        name: port.name,
        protocol: port.protocol,
        internal_port: db_port(port.internal_port),
        external_port: db_port(port.external_port_start)..=db_port(port.external_port_end),
    }))
}

pub async fn range_allocated(
    executor: impl PgExecutor<'_>,
    node: Uuid,
    protocol: NetworkProtocol,
    range: &RangeInclusive<u16>,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM node_ports
               WHERE node = $1 AND protocol = $2 AND start <= $3 AND "end" >= $4
           ) AS "allocated!""#,
        node,
        protocol as NetworkProtocol,
        i32::from(*range.start()),
        i32::from(*range.end())
    )
    .fetch_one(executor)
    .await
}

pub async fn range_taken(
    executor: impl PgExecutor<'_>,
    node: Uuid,
    protocol: NetworkProtocol,
    range: &RangeInclusive<u16>,
    except: Option<i32>,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM server_ports
               JOIN servers ON server_ports.server = servers.id
               WHERE servers.node = $1
                 AND server_ports.protocol = $2
                 AND ($3::int IS NULL OR server_ports.id != $3)
                 AND server_ports.external_port && int4range($4, $5, '[]')
           ) AS "taken!""#,
        node,
        protocol as NetworkProtocol,
        except,
        i32::from(*range.start()),
        i32::from(*range.end())
    )
    .fetch_one(executor)
    .await
}

#[derive(Debug)]
pub struct NewPort<'a> {
    pub server: ServerId,
    pub host: &'a str,
    pub name: &'a str,
    pub protocol: NetworkProtocol,
    pub internal_port: u16,
    pub external_port: RangeInclusive<u16>,
    pub bind: &'a str,
    pub http: bool,
}

pub async fn insert(executor: impl PgExecutor<'_>, port: NewPort<'_>) -> Result<(), sqlx::Error> {
    query!(
        "INSERT INTO server_ports (server, host, name, protocol, internal_port, external_port, bind, http)
         VALUES ($1, $2, $3, $4, $5, int4range($6, $7, '[]'), $8, $9)",
        &port.server,
        port.host,
        port.name,
        port.protocol as NetworkProtocol,
        i32::from(port.internal_port),
        i32::from(*port.external_port.start()),
        i32::from(*port.external_port.end()),
        port.bind,
        port.http
    )
    .execute(executor)
    .await?;
    Ok(())
}

#[derive(Debug, Default)]
pub struct PortChanges {
    pub name: Option<String>,
    pub protocol: Option<NetworkProtocol>,
    pub internal_port: Option<u16>,
    pub external_port: Option<RangeInclusive<u16>>,
    pub host: Option<String>,
    pub bind: Option<String>,
    pub http: Option<bool>,
}

pub async fn update(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
    changes: PortChanges,
) -> Result<(), sqlx::Error> {
    let external = changes.external_port.as_ref();
    query!(
        r#"UPDATE server_ports SET
               name = COALESCE($3, name),
               protocol = COALESCE($4, protocol),
               internal_port = COALESCE($5, internal_port),
               external_port = CASE WHEN $6::int IS NULL THEN external_port
                                    ELSE int4range($6, $7, '[]') END,
               host = COALESCE($8, host),
               bind = COALESCE($9, bind),
               http = COALESCE($10, http)
           WHERE id = $1 AND server = $2"#,
        id,
        &server,
        changes.name,
        changes.protocol as Option<NetworkProtocol>,
        changes.internal_port.map(i32::from),
        external.map(|range| i32::from(*range.start())),
        external.map(|range| i32::from(*range.end())),
        changes.host,
        changes.bind,
        changes.http
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_http(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
    http: bool,
) -> Result<bool, sqlx::Error> {
    let result = query!(
        "UPDATE server_ports SET http = $1 WHERE id = $2 AND server = $3 AND protocol = 'tcp'",
        http,
        id,
        &server,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
) -> Result<bool, sqlx::Error> {
    let result = query!(
        "DELETE FROM server_ports WHERE id = $1 AND server = $2",
        id,
        &server
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() > 0)
}

fn db_port(value: i32) -> u16 {
    u16::try_from(value).expect("database port constraints ensure a u16 value")
}

impl Display for NetworkProtocol {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        })
    }
}

pub(crate) fn merge_ports(ports: &mut Vec<NetworkPort>) {
    let mut remove = None;
    'outer: loop {
        if let Some(remove) = remove.take() {
            ports.remove(remove);
        }
        let ports_clone = ports.clone();
        for port1 in &mut *ports {
            let diff = port1.external_port_end - port1.external_port_start;
            for (index2, port2) in ports_clone.iter().enumerate() {
                if *port1 == *port2 {
                    continue;
                }
                if port2.name == port1.name
                    && port2.external_port_start == port1.external_port_end + 1
                    && port2.internal_port == (port1.internal_port + diff + 1)
                    && port2.protocol == port1.protocol
                    && port2.bind == port1.bind
                    && port2.host == port1.host
                    && port2.http == port1.http
                {
                    port1.external_port_end = port2.external_port_end;
                    remove = Some(index2);
                    ports.remove(index2);
                    continue 'outer;
                }
            }
        }
        break;
    }
}

pub struct RoutablePort {
    pub name: String,
    pub host: String,
    pub http: bool,
    pub protocol: NetworkProtocol,
    pub external_port: i32,
}

pub async fn find_routable(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
) -> Result<Option<RoutablePort>, sqlx::Error> {
    query_as!(
        RoutablePort,
        r#"SELECT name, host, http, protocol AS "protocol: NetworkProtocol",
               lower(external_port) AS "external_port!"
           FROM server_ports
           WHERE id = $1 AND server = $2"#,
        id,
        &server
    )
    .fetch_optional(executor)
    .await
}

pub async fn external_port(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Option<i32>, sqlx::Error> {
    query_scalar!(
        r#"SELECT lower(external_port) AS "external_port!" FROM server_ports WHERE id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await
}
