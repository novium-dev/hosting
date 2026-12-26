use crate::db::server::ports::NetworkProtocol;
use sqlx::{PgExecutor, query, query_as, query_scalar};
use uuid::Uuid;

pub struct NodePortRange {
    pub protocol: NetworkProtocol,
    pub start: i32,
    pub end: i32,
}

pub async fn insert(
    executor: impl PgExecutor<'_>,
    node: Uuid,
    protocol: NetworkProtocol,
    start: u16,
    end: u16,
) -> Result<i32, sqlx::Error> {
    query_scalar!(
        r#"INSERT INTO node_ports (node, protocol, start, "end") VALUES ($1, $2, $3, $4) RETURNING id"#,
        node,
        protocol as NetworkProtocol,
        i32::from(start),
        i32::from(end),
    )
    .fetch_one(executor)
    .await
}

pub async fn lock(
    executor: impl PgExecutor<'_>,
    node: Uuid,
    id: i32,
) -> Result<Option<NodePortRange>, sqlx::Error> {
    query_as!(
        NodePortRange,
        r#"SELECT protocol AS "protocol: NetworkProtocol", start, "end"
           FROM node_ports
           WHERE id = $1 AND node = $2
           FOR UPDATE"#,
        id,
        node,
    )
    .fetch_optional(executor)
    .await
}

pub async fn range_in_use(
    executor: impl PgExecutor<'_>,
    node: Uuid,
    range: &NodePortRange,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT (COUNT(*) > 0) AS "exists!"
           FROM server_ports
           JOIN servers ON server_ports.server = servers.id
           WHERE servers.node = $1
           AND server_ports.protocol = $2
           AND server_ports.external_port && int4range($3, $4, '[]')"#,
        node,
        range.protocol as NetworkProtocol,
        range.start,
        range.end,
    )
    .fetch_one(executor)
    .await
}

pub async fn delete(executor: impl PgExecutor<'_>, node: Uuid, id: i32) -> Result<(), sqlx::Error> {
    query!(
        "DELETE FROM node_ports WHERE id = $1 AND node = $2",
        id,
        node,
    )
    .execute(executor)
    .await?;
    Ok(())
}
