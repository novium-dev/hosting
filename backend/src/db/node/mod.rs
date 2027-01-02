use crate::Backend;
use crate::db::server::ports::NetworkProtocol;
use core::ops::Deref;
use daemon_common::sdk::DaemonSDK;
use daemon_common::service::DaemonServicesURLWithUserKey;
use serde::Serialize;
use sqlx::{PgConnection, PgExecutor, query, query_as, query_scalar};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tracing::error;
use url::Url;
use uuid::Uuid;

pub mod ports;

#[derive(Clone)]
pub struct BackendNode {
    pub id: Uuid,
    pub services: Arc<dyn DaemonServicesURLWithUserKey + Send + Sync + 'static>,
    pub display: String,
    pub maintenance: bool,
    pub default_host: String,
    pub default_bind: String,
    pub ssh_host: Option<String>,
    pub ssh_port: Option<u16>,
    pub server_storages: Vec<String>,
    pub backup_storages: Vec<String>,
    pub ports: Vec<NodePortAllocation>,
    pub overallocation: u16,
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct NodePortAllocation {
    pub id: i32,
    pub node: Uuid,
    pub protocol: NetworkProtocol,
    pub start: i32,
    pub end: i32,
}

impl Deref for BackendNode {
    type Target = dyn DaemonServicesURLWithUserKey + Send + Sync + 'static;

    fn deref(&self) -> &Self::Target {
        &*self.services
    }
}

impl BackendNode {
    pub(crate) fn default_host(&self) -> &str {
        &self.default_host
    }

    pub(crate) fn default_bind(&self) -> &str {
        &self.default_bind
    }
}

impl Backend {
    pub(crate) async fn load_nodes(&self, conn: &mut PgConnection) -> Result<(), sqlx::Error> {
        let mut ports: HashMap<Uuid, Vec<NodePortAllocation>> = HashMap::new();
        for port in query_as!(
            NodePortAllocation,
            r#"SELECT id, node, protocol AS "protocol: NetworkProtocol", start, "end" FROM node_ports"#
        )
        .fetch_all(&mut *conn)
        .await?
        {
            ports.entry(port.node).or_default().push(port);
        }

        let mut nodes = HashMap::new();

        for node in query!(
            r#"SELECT
                id, url, display, maintenance AS "maintenance: bool", default_host, default_bind,
                ssh_host, ssh_port, overallocation,
                ARRAY(SELECT storage FROM node_server_storages WHERE node = nodes.id)
                    AS "server_storages!",
                ARRAY(SELECT storage FROM node_backup_storages WHERE node = nodes.id)
                    AS "backup_storages!"
             FROM nodes"#
        )
        .fetch_all(&mut *conn)
        .await?
        {
            let id = node.id;

            let sdk = Arc::new(
                DaemonSDK::builder()
                    .with_identifier(id)
                    .with_root_key(Arc::clone(&self.root_key))
                    .with_backend_key(Arc::clone(&self.key))
                    .with_url(
                        Url::parse(&node.url).map_err(|err| sqlx::Error::Decode(Box::new(err)))?,
                    )
                    .with_user_key(self.user_key.clone())
                    .build(),
            );

            let services = sdk;

            nodes.insert(
                id,
                Arc::new(BackendNode {
                    id,
                    services,
                    display: node.display,
                    maintenance: node.maintenance,
                    default_host: node.default_host,
                    default_bind: node.default_bind,
                    ssh_host: node.ssh_host,
                    ssh_port: node.ssh_port.and_then(|port| u16::try_from(port).ok()),
                    server_storages: node.server_storages,
                    backup_storages: node.backup_storages,
                    ports: ports.remove(&id).unwrap_or_default(),
                    overallocation: u16::try_from(node.overallocation).unwrap_or(100),
                }),
            );
        }

        *self.nodes.write().await = nodes;

        Ok(())
    }

    pub(crate) async fn node(&self, id: Uuid) -> Option<Arc<BackendNode>> {
        self.nodes.read().await.get(&id).cloned()
    }

    pub(crate) async fn node_exists(&self, id: Uuid) -> bool {
        self.nodes.read().await.contains_key(&id)
    }
}

pub(crate) async fn used_ports(
    conn: impl PgExecutor<'_>,
    node: Uuid,
) -> Result<HashMap<NetworkProtocol, HashSet<u16>>, sqlx::Error> {
    let mut used: HashMap<NetworkProtocol, HashSet<u16>> = HashMap::new();
    for row in query!(
        r#"SELECT
               server_ports.protocol AS "protocol: NetworkProtocol",
               lower(server_ports.external_port) AS "external_port_start!",
               upper(server_ports.external_port) - 1 AS "external_port_end!"
           FROM servers
           JOIN server_ports ON server_ports.server = servers.id
           WHERE servers.node = $1"#,
        node
    )
    .fetch_all(conn)
    .await?
    {
        used.entry(row.protocol).or_default().extend(
            (row.external_port_start..=row.external_port_end)
                .filter_map(|port| u16::try_from(port).ok()),
        );
    }
    Ok(used)
}

pub(crate) async fn insert_storages(
    conn: &mut PgConnection,
    id: &Uuid,
    storages: Vec<String>,
    backups: Vec<String>,
) -> Result<(), sqlx::Error> {
    for storage_id in storages {
        query!(
            r#"INSERT INTO node_server_storages (node,storage) VALUES ($1, $2)"#,
            id,
            storage_id
        )
        .execute(&mut *conn)
        .await
        .inspect_err(|err| {
            error!("Failed to insert node (server_storage, insertion): {err:?}");
        })?;
    }
    for storage_id in backups {
        query!(
            r#"INSERT INTO node_backup_storages (node,storage) VALUES ($1, $2)"#,
            id,
            storage_id
        )
        .execute(&mut *conn)
        .await
        .inspect_err(|err| error!("Failed to insert node (backup_storage, insertion): {err:?}"))?;
    }
    Ok(())
}

pub(crate) async fn replace_storages(
    conn: &mut PgConnection,
    id: &Uuid,
    storages: Vec<String>,
    backups: Vec<String>,
) -> Result<(), sqlx::Error> {
    query!("DELETE FROM node_server_storages WHERE node = $1", id)
        .execute(&mut *conn)
        .await
        .inspect_err(|err| error!("Unable to delete prior server storages: {err:?}"))?;
    query!("DELETE FROM node_backup_storages WHERE node = $1", id)
        .execute(&mut *conn)
        .await
        .inspect_err(|err| error!("Unable to delete prior backup storages: {err:?}"))?;

    insert_storages(conn, id, storages, backups).await
}

pub async fn server_counts(
    executor: impl PgExecutor<'_>,
) -> Result<HashMap<Uuid, i64>, sqlx::Error> {
    Ok(
        query!(r#"SELECT node, COUNT(*) AS "count!" FROM servers GROUP BY node"#)
            .fetch_all(executor)
            .await?
            .into_iter()
            .map(|row| (row.node, row.count))
            .collect(),
    )
}

pub async fn has_servers(executor: impl PgExecutor<'_>, id: Uuid) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT (COUNT(*) > 0) AS "exists!" FROM servers WHERE node = $1"#,
        id
    )
    .fetch_one(executor)
    .await
}

pub async fn group_ids(
    executor: impl PgExecutor<'_>,
) -> Result<HashMap<Uuid, Vec<i32>>, sqlx::Error> {
    let mut groups: HashMap<Uuid, Vec<i32>> = HashMap::new();
    for row in query!("SELECT node, group_id FROM node_groups")
        .fetch_all(executor)
        .await?
    {
        groups.entry(row.node).or_default().push(row.group_id);
    }
    Ok(groups)
}

pub struct NodeGroup {
    pub group_id: i32,
    pub parent: Option<i32>,
    pub name: String,
    pub label: String,
    pub daemon_name: String,
    pub cpu: Option<f32>,
    pub ram: Option<i32>,
    pub swap: Option<i32>,
    pub pids: Option<i32>,
    pub server_count: i64,
}

pub async fn groups(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Vec<NodeGroup>, sqlx::Error> {
    query_as!(
        NodeGroup,
        r#"SELECT node_groups.group_id, group_paths.parent, group_paths.name AS "name!", group_paths.label AS "label!",
                  group_paths.daemon_name AS "daemon_name!", node_groups.cpu, node_groups.ram, node_groups.swap, node_groups.pids,
                  COUNT(servers.id) AS "server_count!"
           FROM node_groups
           JOIN group_paths ON group_paths.id = node_groups.group_id
           LEFT JOIN servers ON servers.node = node_groups.node AND servers.group_id = node_groups.group_id
           WHERE node_groups.node = $1
           GROUP BY node_groups.node, node_groups.group_id, group_paths.parent, group_paths.name, group_paths.label,
                    group_paths.daemon_name, group_paths.path
           ORDER BY group_paths.path"#,
        id
    )
    .fetch_all(executor)
    .await
}

pub async fn set_connection(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    url: &str,
    ssh_port: Option<i32>,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE nodes SET url = $1, ssh_port = $2 WHERE id = $3",
        url,
        ssh_port,
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_maintenance(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    maintenance: bool,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE nodes SET maintenance = $1 WHERE id = $2",
        maintenance,
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn set_overallocation(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    overallocation: u16,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE nodes SET overallocation = $1 WHERE id = $2",
        i32::from(overallocation),
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    query!("DELETE FROM nodes WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(())
}

pub struct NewNode<'a> {
    pub id: Uuid,
    pub display: &'a str,
    pub url: &'a str,
    pub default_bind: &'a str,
    pub default_host: &'a str,
    pub ssh_host: Option<&'a str>,
    pub ssh_port: Option<i32>,
}

impl NewNode<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
        query!(
            "INSERT INTO nodes (id, display, url, default_bind, default_host, ssh_host, ssh_port)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            self.id,
            self.display,
            self.url,
            self.default_bind,
            self.default_host,
            self.ssh_host,
            self.ssh_port
        )
        .execute(executor)
        .await?;
        Ok(())
    }
}
