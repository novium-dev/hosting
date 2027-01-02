use crate::Backend;
use crate::db::group::{self, GroupRef};
use crate::db::node::{BackendNode, NodePortAllocation, used_ports};
use crate::db::server::ports::NetworkProtocol;
use crate::templates::TemplatePortDefinition;
use daemon_common::service::resource::ResourceResponse;
use futures::future::join_all;
use serde::Serialize;
use sqlx::types::Json;
use sqlx::{PgExecutor, query, query_scalar};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use tracing::warn;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DeployConfig {
    pub id: i32,
    pub name: String,
    pub group: GroupRef,
    pub template: String,
    pub variables: HashMap<String, String>,
    pub cpu: f32,
    pub ram: u32,
    pub swap: u32,
    pub pids: u32,
    pub disk: Option<u64>,
    pub internet_access: bool,
    pub backup_limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Demand {
    pub cpu: f64,
    pub ram: u64,
    pub swap: u64,
    pub disk: Option<u64>,
}

impl From<&DeployConfig> for Demand {
    fn from(config: &DeployConfig) -> Self {
        Self {
            cpu: f64::from(config.cpu),
            ram: u64::from(config.ram),
            swap: u64::from(config.swap),
            disk: config.disk,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeCapacity {
    pub cpu: f64,
    pub ram: u64,
    pub swap: u64,
    pub storage: HashMap<String, u64>,
}

impl NodeCapacity {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "capacities are far below the precision limits of f64"
    )]
    pub fn from_metrics(metrics: &ResourceResponse, overallocation: u16) -> Self {
        let factor = f64::from(overallocation) / 100.0f64;
        let scale = |value: u64| (value as f64 * factor) as u64;
        let limited =
            |hardware: u64, limit: Option<u64>| limit.map_or(hardware, |limit| hardware.min(limit));

        let cpu = metrics.server.cpu_limit_effective.map_or_else(
            || f64::from(metrics.cpu_count),
            |limit| limit.min(f64::from(metrics.cpu_count)),
        );

        Self {
            cpu: cpu * factor,
            ram: scale(limited(
                metrics.mem_total,
                metrics.server.mem_limit_effective,
            )),
            swap: scale(limited(
                metrics.swap_total,
                metrics.server.swap_limit_effective,
            )),
            storage: metrics
                .storage
                .server
                .iter()
                .map(|(id, entry)| (id.clone(), scale(entry.total)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeAllocation {
    pub cpu: f64,
    pub ram: u64,
    pub swap: u64,
    pub storage: HashMap<String, u64>,
}

pub struct Placement {
    pub node: Arc<BackendNode>,
    pub storage: String,
    pub ports: HashMap<String, u16>,
}

#[expect(clippy::cast_precision_loss, reason = "only used to rank nodes")]
pub fn fit(
    capacity: &NodeCapacity,
    allocation: &NodeAllocation,
    demand: &Demand,
    storages: &[String],
) -> Option<(String, f64)> {
    let free_cpu = capacity.cpu - allocation.cpu - demand.cpu;
    let free_ram = capacity
        .ram
        .checked_sub(allocation.ram)?
        .checked_sub(demand.ram)?;
    if free_cpu < 0.0f64 {
        return None;
    }
    if demand.swap > 0 && allocation.swap.saturating_add(demand.swap) > capacity.swap {
        return None;
    }

    let storage = storages.iter().find(|storage| {
        demand.disk.is_none_or(|disk| {
            capacity.storage.get(*storage).is_some_and(|total| {
                allocation
                    .storage
                    .get(*storage)
                    .copied()
                    .unwrap_or_default()
                    .saturating_add(disk)
                    <= *total
            })
        })
    })?;

    let cpu_score = if capacity.cpu > 0.0f64 {
        free_cpu / capacity.cpu
    } else {
        0.0f64
    };
    let ram_score = if capacity.ram > 0 {
        free_ram as f64 / capacity.ram as f64
    } else {
        0.0f64
    };

    Some((storage.clone(), cpu_score.min(ram_score)))
}

type BindingKey = (bool, u16, String);
type Binding<'a> = (Vec<&'a str>, HashSet<NetworkProtocol>);

pub fn allocate_ports(
    definitions: &HashMap<String, TemplatePortDefinition>,
    allocations: &[NodePortAllocation],
    used: &HashMap<NetworkProtocol, HashSet<u16>>,
) -> Option<HashMap<String, u16>> {
    let mut bindings: BTreeMap<BindingKey, Binding<'_>> = BTreeMap::new();
    for (name, definition) in definitions {
        let key = if definition.remappable {
            (true, definition.internal_port, name.clone())
        } else {
            (false, definition.internal_port, String::new())
        };
        let entry = bindings.entry(key).or_default();
        entry.0.push(name);
        entry.1.insert(definition.protocol);
    }

    let mut taken: HashMap<NetworkProtocol, HashSet<u16>> = HashMap::new();
    let mut result = HashMap::with_capacity(definitions.len());

    for ((_, internal_port, _), (names, protocols)) in bindings {
        let available = |port: u16, taken: &HashMap<NetworkProtocol, HashSet<u16>>| {
            protocols.iter().all(|protocol| {
                allocations.iter().any(|allocation| {
                    allocation.protocol == *protocol
                        && allocation.start <= i32::from(port)
                        && allocation.end >= i32::from(port)
                }) && !used
                    .get(protocol)
                    .is_some_and(|ports| ports.contains(&port))
                    && !taken
                        .get(protocol)
                        .is_some_and(|ports| ports.contains(&port))
            })
        };

        let mut candidates: Vec<u16> = allocations
            .iter()
            .filter(|allocation| protocols.contains(&allocation.protocol))
            .flat_map(|allocation| allocation.start..=allocation.end)
            .filter_map(|port| u16::try_from(port).ok())
            .collect();
        candidates.sort_unstable();
        candidates.dedup();

        let port = core::iter::once(internal_port)
            .chain(candidates)
            .find(|port| available(*port, &taken))?;

        for protocol in protocols {
            taken.entry(protocol).or_default().insert(port);
        }
        for name in names {
            result.insert(name.to_owned(), port);
        }
    }

    Some(result)
}

impl Backend {
    pub async fn load_deploy_configs(
        &self,
        id: Option<i32>,
    ) -> Result<Vec<DeployConfig>, sqlx::Error> {
        Ok(query!(
            r#"SELECT deploy_configs.id, deploy_configs.name, deploy_configs.group_id,
                      group_paths.label AS "group_label!", deploy_configs.template,
                      deploy_configs.variables AS "variables: Json<HashMap<String, String>>",
                      deploy_configs.cpu, deploy_configs.ram, deploy_configs.swap, deploy_configs.pids, deploy_configs.disk,
                      deploy_configs.internet_access, deploy_configs.backup_limit
               FROM deploy_configs
               JOIN group_paths ON group_paths.id = deploy_configs.group_id
               WHERE $1::integer IS NULL OR deploy_configs.id = $1
               ORDER BY deploy_configs.name"#,
            id
        )
        .fetch_all(&*self.database)
        .await?
        .into_iter()
        .map(|row| DeployConfig {
            id: row.id,
            name: row.name,
            group: GroupRef {
                id: row.group_id,
                label: row.group_label,
            },
            template: row.template,
            variables: row.variables.0,
            cpu: row.cpu,
            ram: row.ram.cast_unsigned(),
            swap: row.swap.cast_unsigned(),
            pids: row.pids.cast_unsigned(),
            disk: row.disk.map(i64::cast_unsigned),
            internet_access: row.internet_access,
            backup_limit: row.backup_limit.map(i32::cast_unsigned),
        })
        .collect())
    }

    pub async fn place_deploy(
        &self,
        config: &DeployConfig,
        definitions: &HashMap<String, TemplatePortDefinition>,
        node: Option<Uuid>,
    ) -> Result<Option<Placement>, sqlx::Error> {
        let members: HashSet<Uuid> = group::member_nodes(&*self.database, config.group.id)
            .await?
            .into_iter()
            .collect();

        let candidates: Vec<Arc<BackendNode>> = self
            .nodes
            .read()
            .await
            .values()
            .filter(|candidate| {
                members.contains(&candidate.id)
                    && !candidate.maintenance
                    && node.is_none_or(|node| node == candidate.id)
            })
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }

        let node_ids: Vec<Uuid> = candidates.iter().map(|node| node.id).collect();
        let mut allocations: HashMap<Uuid, NodeAllocation> = HashMap::new();
        for row in query!(
            r#"SELECT node, storage,
                      COALESCE(SUM(cpu), 0)::float8 AS "cpu!",
                      COALESCE(SUM(ram), 0)::bigint AS "ram!",
                      COALESCE(SUM(swap), 0)::bigint AS "swap!",
                      COALESCE(SUM(disk), 0)::bigint AS "disk!"
               FROM servers
               WHERE node = ANY($1)
               GROUP BY node, storage"#,
            &node_ids
        )
        .fetch_all(&*self.database)
        .await?
        {
            let allocation = allocations.entry(row.node).or_default();
            allocation.cpu += row.cpu;
            allocation.ram = allocation.ram.saturating_add(row.ram.cast_unsigned());
            allocation.swap = allocation.swap.saturating_add(row.swap.cast_unsigned());
            allocation
                .storage
                .insert(row.storage, row.disk.cast_unsigned());
        }

        let metrics = join_all(candidates.iter().map(|node| async move {
            node.resource_info()
                .await
                .inspect_err(|err| {
                    warn!(
                        "Skipping node {} for deploy, metrics unavailable: {err:?}",
                        node.id
                    );
                })
                .ok()
        }))
        .await;

        let demand = Demand::from(config);
        let mut best: Option<(f64, Placement)> = None;
        for (node, metrics) in candidates.into_iter().zip(metrics) {
            let Some(metrics) = metrics else {
                continue;
            };
            let capacity = NodeCapacity::from_metrics(&metrics, node.overallocation);
            let allocation = allocations.remove(&node.id).unwrap_or_default();
            let Some((storage, score)) =
                fit(&capacity, &allocation, &demand, &node.server_storages)
            else {
                continue;
            };
            if best.as_ref().is_some_and(|(best, _)| *best >= score) {
                continue;
            }
            let used = used_ports(&*self.database, node.id).await?;
            let Some(ports) = allocate_ports(definitions, &node.ports, &used) else {
                continue;
            };
            best = Some((
                score,
                Placement {
                    node,
                    storage,
                    ports,
                },
            ));
        }

        Ok(best.map(|(_, placement)| placement))
    }
}

pub struct DeployConfigFields<'a> {
    pub name: &'a str,
    pub group: i32,
    pub template: &'a str,
    pub variables: &'a HashMap<String, String>,
    pub cpu: f32,
    pub ram: u32,
    pub swap: u32,
    pub pids: u32,
    pub disk: Option<u64>,
    pub internet_access: bool,
    pub backup_limit: Option<u32>,
}

impl DeployConfigFields<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<i32, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO deploy_configs (name, group_id, template, variables, cpu, ram, swap, disk, internet_access, backup_limit, pids)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id"#,
            self.name,
            self.group,
            self.template,
            Json(self.variables) as _,
            self.cpu,
            self.ram.cast_signed(),
            self.swap.cast_signed(),
            self.disk.map(u64::cast_signed),
            self.internet_access,
            self.backup_limit.map(u32::cast_signed),
            self.pids.cast_signed(),
        )
        .fetch_one(executor)
        .await
    }

    pub async fn update(
        &self,
        executor: impl PgExecutor<'_>,
        id: i32,
    ) -> Result<bool, sqlx::Error> {
        let updated = query!(
            r#"UPDATE deploy_configs SET name = $2, group_id = $3, template = $4, variables = $5, cpu = $6,
                      ram = $7, swap = $8, disk = $9, internet_access = $10, backup_limit = $11, pids = $12
               WHERE id = $1"#,
            id,
            self.name,
            self.group,
            self.template,
            Json(self.variables) as _,
            self.cpu,
            self.ram.cast_signed(),
            self.swap.cast_signed(),
            self.disk.map(u64::cast_signed),
            self.internet_access,
            self.backup_limit.map(u32::cast_signed),
            self.pids.cast_signed(),
        )
        .execute(executor)
        .await?;
        Ok(updated.rows_affected() > 0)
    }
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    let deleted = query!("DELETE FROM deploy_configs WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(deleted.rows_affected() > 0)
}
