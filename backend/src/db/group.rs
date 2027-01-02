use serde::{Deserialize, Serialize};
use sqlx::{Executor, PgExecutor, Postgres, query, query_as, query_scalar};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_GROUP_NAME_LENGTH: usize = 64;

pub const MAX_GROUP_DEPTH: i32 = 16;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct GroupLimits {
    pub cpu: Option<f32>,
    pub ram: Option<u32>,
    pub swap: Option<u32>,
    pub pids: Option<u32>,
}

impl GroupLimits {
    #[must_use]
    pub fn from_db(
        cpu: Option<f32>,
        ram: Option<i32>,
        swap: Option<i32>,
        pids: Option<i32>,
    ) -> Self {
        Self {
            cpu,
            ram: ram.map(i32::cast_unsigned),
            swap: swap.map(i32::cast_unsigned),
            pids: pids.map(i32::cast_unsigned),
        }
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.cpu.is_none_or(|cpu| cpu.is_finite() && cpu > 0.0)
            && self.ram.is_none_or(|ram| ram > 0)
            && self
                .pids
                .is_none_or(|pids| pids > 0 && pids <= i32::MAX.cast_unsigned())
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct GroupRef {
    pub id: i32,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct GroupPath {
    pub id: i32,
    pub parent: Option<i32>,
    pub label: String,
    pub daemon_name: String,
    pub depth: i32,
}

#[must_use]
pub fn normalize_group_name(name: &str) -> Option<String> {
    let name = name.trim();
    let length = name.chars().count();
    (length > 0 && length <= MAX_GROUP_NAME_LENGTH && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
}

pub async fn group_path(
    conn: impl Executor<'_, Database = Postgres>,
    id: i32,
) -> Result<Option<GroupPath>, sqlx::Error> {
    Ok(query!(
        r#"SELECT id AS "id!", parent, label AS "label!", daemon_name AS "daemon_name!", depth AS "depth!"
           FROM group_paths WHERE id = $1"#,
        id
    )
    .fetch_optional(conn)
    .await?
    .map(|row| GroupPath {
        id: row.id,
        parent: row.parent,
        label: row.label,
        daemon_name: row.daemon_name,
        depth: row.depth,
    }))
}

pub async fn group_labels(
    conn: impl Executor<'_, Database = Postgres>,
) -> Result<HashMap<i32, String>, sqlx::Error> {
    Ok(
        query!(r#"SELECT id AS "id!", label AS "label!" FROM group_paths"#)
            .fetch_all(conn)
            .await?
            .into_iter()
            .map(|row| (row.id, row.label))
            .collect(),
    )
}

pub fn group_refs(
    labels: &HashMap<i32, String>,
    ids: impl IntoIterator<Item = i32>,
) -> Vec<GroupRef> {
    let mut refs: Vec<GroupRef> = ids
        .into_iter()
        .filter_map(|id| {
            labels.get(&id).map(|label| GroupRef {
                id,
                label: label.clone(),
            })
        })
        .collect();
    refs.sort_by(|left, right| left.label.cmp(&right.label));
    refs
}

pub async fn node_in_group(
    conn: impl Executor<'_, Database = Postgres>,
    node: Uuid,
    group: i32,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM node_groups WHERE node = $1 AND group_id = $2) AS "exists!""#,
        node,
        group
    )
    .fetch_one(conn)
    .await
}

pub async fn all_groups_exist(
    conn: impl Executor<'_, Database = Postgres>,
    groups: &[i32],
) -> Result<bool, sqlx::Error> {
    let found = query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM groups WHERE id = ANY($1)"#,
        groups
    )
    .fetch_one(conn)
    .await?;
    let unique: HashSet<&i32> = groups.iter().collect();
    Ok(usize::try_from(found).is_ok_and(|found| found == unique.len()))
}

pub struct Group {
    pub id: i32,
    pub name: String,
    pub parent: Option<i32>,
    pub label: String,
    pub deploy_config_count: i64,
    pub database_host_count: i64,
}

pub async fn list(executor: impl PgExecutor<'_>) -> Result<Vec<Group>, sqlx::Error> {
    query_as!(
        Group,
        r#"SELECT group_paths.id AS "id!", group_paths.name AS "name!", group_paths.parent,
                  group_paths.label AS "label!",
                  (SELECT COUNT(*) FROM deploy_configs WHERE deploy_configs.group_id = group_paths.id) AS "deploy_config_count!",
                  (SELECT COUNT(*) FROM database_host_groups WHERE database_host_groups.group_id = group_paths.id) AS "database_host_count!"
           FROM group_paths
           ORDER BY group_paths.path"#
    )
    .fetch_all(executor)
    .await
}

pub struct GroupNode {
    pub group_id: i32,
    pub node: Uuid,
    pub cpu: Option<f32>,
    pub ram: Option<i32>,
    pub swap: Option<i32>,
    pub pids: Option<i32>,
    pub server_count: i64,
}

pub async fn nodes(executor: impl PgExecutor<'_>) -> Result<Vec<GroupNode>, sqlx::Error> {
    query_as!(
        GroupNode,
        r#"SELECT node_groups.group_id, node_groups.node, node_groups.cpu, node_groups.ram, node_groups.swap, node_groups.pids,
                  COUNT(servers.id) AS "server_count!"
           FROM node_groups
           LEFT JOIN servers ON servers.node = node_groups.node AND servers.group_id = node_groups.group_id
           GROUP BY node_groups.node, node_groups.group_id
           ORDER BY node_groups.node"#
    )
    .fetch_all(executor)
    .await
}

pub async fn insert(
    executor: impl PgExecutor<'_>,
    name: &str,
    parent: Option<i32>,
) -> Result<i32, sqlx::Error> {
    query_scalar!(
        "INSERT INTO groups (name, parent) VALUES ($1, $2) RETURNING id",
        name,
        parent
    )
    .fetch_one(executor)
    .await
}

pub async fn has_subgroups(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM groups WHERE parent = $1) AS "exists!""#,
        id
    )
    .fetch_one(executor)
    .await
}

pub async fn member_nodes(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Vec<Uuid>, sqlx::Error> {
    query_scalar!("SELECT node FROM node_groups WHERE group_id = $1", id)
        .fetch_all(executor)
        .await
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<(), sqlx::Error> {
    query!("DELETE FROM groups WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(())
}

pub async fn set_node_limits(
    executor: impl PgExecutor<'_>,
    id: i32,
    node: Uuid,
    limits: &GroupLimits,
) -> Result<(), sqlx::Error> {
    query!(
        r#"INSERT INTO node_groups (node, group_id, cpu, ram, swap, pids) VALUES ($1, $2, $3, $4, $5, $6)
           ON CONFLICT (node, group_id) DO UPDATE SET cpu = $3, ram = $4, swap = $5, pids = $6"#,
        node,
        id,
        limits.cpu,
        limits.ram.map(u32::cast_signed),
        limits.swap.map(u32::cast_signed),
        limits.pids.map(u32::cast_signed),
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn subgroups_on_node(
    executor: impl PgExecutor<'_>,
    id: i32,
    node: Uuid,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM node_groups
               JOIN groups ON groups.id = node_groups.group_id
               WHERE node_groups.node = $1 AND groups.parent = $2
           ) AS "exists!""#,
        node,
        id
    )
    .fetch_one(executor)
    .await
}

pub async fn remove_node(
    executor: impl PgExecutor<'_>,
    id: i32,
    node: Uuid,
) -> Result<bool, sqlx::Error> {
    let deleted = query!(
        "DELETE FROM node_groups WHERE node = $1 AND group_id = $2",
        node,
        id,
    )
    .execute(executor)
    .await?;
    Ok(deleted.rows_affected() > 0)
}
