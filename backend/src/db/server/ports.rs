use crate::db::server::ServerId;
use core::fmt::{Display, Formatter};
use core::ops::RangeInclusive;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, query};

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
                    internal_port: u16::try_from(port.internal_port)
                        .expect("database port constraints ensure a u16 value"),
                    external_port: u16::try_from(port.external_port_start)
                        .expect("database port constraints ensure a u16 value")
                        ..=u16::try_from(port.external_port_end)
                            .expect("database port constraints ensure a u16 value"),
                },
            )
        })
        .collect())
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
