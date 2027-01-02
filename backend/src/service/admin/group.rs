use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::AdminPermissions;
use crate::db::group::{
    self, GroupLimits, MAX_GROUP_DEPTH, group_path, node_in_group, normalize_group_name,
};
use crate::service::admin::group::group_admin_service_error::{
    AssignGroupNodeError, CreateGroupError, DeleteGroupError, ListGroupsError, RemoveGroupNodeError,
};
use crate::service::*;
use crate::utils::task::detached_transaction;
use daemon_common::service::group::group_service_error::ConfigureGroupError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::error;
use uuid::Uuid;
use zelus::service;

define_path_variable!(group_id "The group identifier");
define_path_variable!(node_id "The node identifier");

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct CreateGroupPayload {
    pub(crate) name: String,
    pub(crate) parent: Option<i32>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct GroupInfo {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) parent: Option<i32>,
    pub(crate) label: String,
    pub(crate) nodes: Vec<GroupNodeInfo>,
    pub(crate) deploy_config_count: i64,
    pub(crate) database_host_count: i64,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct GroupNodeInfo {
    pub(crate) node: Uuid,
    pub(crate) limits: GroupLimits,
    pub(crate) server_count: i64,
}

#[service(path = "/admin/group", tag = "group", no_sdk)]
pub(crate) impl GroupAdminService for Backend {
    /// Lists all groups in tree order, parents before their subgroups, with the nodes assigned
    /// to them, the limits each group has on those nodes and how many deploy configs and
    /// database hosts use the group.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::NODES_VIEW`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_groups(&self, #[special] auth: Authentication) -> Result<Vec<GroupInfo>, _> {
        auth.require::<_, _, ListGroupsError>((), AdminPermissions::NODES_VIEW)?;

        let mut nodes: HashMap<i32, Vec<GroupNodeInfo>> = HashMap::new();
        for row in group::nodes(&*self.database).await? {
            nodes.entry(row.group_id).or_default().push(GroupNodeInfo {
                limits: GroupLimits::from_db(row.cpu, row.ram, row.swap, row.pids),
                node: row.node,
                server_count: row.server_count,
            });
        }

        Ok(group::list(&*self.database)
            .await?
            .into_iter()
            .map(|row| GroupInfo {
                id: row.id,
                name: row.name,
                parent: row.parent,
                label: row.label,
                nodes: nodes.remove(&row.id).unwrap_or_default(),
                deploy_config_count: row.deploy_config_count,
                database_host_count: row.database_host_count,
            })
            .collect())
    }

    /// Creates a group and returns its id. Groups are global and only take effect on the nodes
    /// assigned to them.
    ///
    /// Set `parent` to create a subgroup. On every node the limits of a parent group also
    /// apply to its subgroups, and groups can be nested at most 16 levels deep. Names are
    /// free text and only have to be unique among the groups sharing a parent.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::NODES_MANAGE`].
    #[route("", method = PUT)]
    #[error(group::{not_found, invalid_name, already_exists <- [sql:unique], too_deep}, auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn create_group(
        &self,
        #[special] auth: Authentication,
        group: CreateGroupPayload,
    ) -> Result<i32, _> {
        auth.require::<_, _, CreateGroupError>((), AdminPermissions::NODES_MANAGE)?;

        let name = normalize_group_name(&group.name).ok_or(CreateGroupError::GroupInvalidName)?;

        if let Some(parent) = group.parent {
            let parent = group_path(&*self.database, parent)
                .await?
                .ok_or(CreateGroupError::GroupNotFound)?;
            if parent.depth >= MAX_GROUP_DEPTH {
                return Err(CreateGroupError::GroupTooDeep);
            }
        }

        Ok(group::insert(&*self.database, &name, group.parent).await?)
    }

    /// Deletes a group and removes it from every node. Servers in the group leave it and pick
    /// up the change on their next start. Groups with subgroups or used by deploy configs
    /// can't be deleted.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::NODES_MANAGE`].
    #[route("/{group_id}", method = DELETE)]
    #[error(group::{not_found, has_subgroups, in_use <- [sql:foreign_key]}, node::failure, auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn delete_group(&self, #[special] auth: Authentication, group_id: i32) -> Result<(), _> {
        auth.require::<_, _, DeleteGroupError>((), AdminPermissions::NODES_MANAGE)?;

        let backend = self.clone();
        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let group = group_path(&mut **tx, group_id)
                    .await?
                    .ok_or(DeleteGroupError::GroupNotFound)?;

                if group::has_subgroups(&mut **tx, group_id).await? {
                    return Err(DeleteGroupError::GroupHasSubgroups);
                }

                let members = group::member_nodes(&mut **tx, group_id).await?;
                group::delete(&mut **tx, group_id).await?;

                let nodes = backend.nodes.read().await.clone();
                for node in members.iter().filter_map(|id| nodes.get(id)) {
                    node.delete_group(group.daemon_name.clone())
                        .await
                        .map_err(|err| {
                            error!("Failed to delete group on node {}: {err:?}", node.id);
                            DeleteGroupError::NodeFailure
                        })?;
                }

                Ok(())
            })
        })
        .await
    }

    /// Assigns a node to a group, or updates the limits the group has on that node. Omitted
    /// limits are unlimited. A subgroup can only be assigned to nodes its parent group is
    /// assigned to.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::NODES_MANAGE`].
    #[route("/{group_id}/nodes/{node_id}", method = PUT)]
    #[error(group::{not_found, invalid_name, limits_invalid, parent_not_on_node}, node::{not_found, failure}, auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn assign_group_node(
        &self,
        #[special] auth: Authentication,
        group_id: i32,
        node_id: Uuid,
        limits: GroupLimits,
    ) -> Result<(), _> {
        auth.require::<_, _, AssignGroupNodeError>((), AdminPermissions::NODES_MANAGE)?;

        if !limits.is_valid() {
            return Err(AssignGroupNodeError::GroupLimitsInvalid);
        }

        let node = self
            .node(node_id)
            .await
            .ok_or(AssignGroupNodeError::NodeNotFound)?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let group = group_path(&mut **tx, group_id)
                    .await?
                    .ok_or(AssignGroupNodeError::GroupNotFound)?;

                if let Some(parent) = group.parent
                    && !node_in_group(&mut **tx, node_id, parent).await?
                {
                    return Err(AssignGroupNodeError::GroupParentNotOnNode);
                }

                group::set_node_limits(&mut **tx, group_id, node_id, &limits).await?;

                node.configure_group(
                    group.daemon_name,
                    limits.cpu,
                    limits.ram,
                    limits.swap,
                    limits.pids,
                )
                .await
                .map_err(|err| match err {
                    ConfigureGroupError::GroupInvalidName => AssignGroupNodeError::GroupInvalidName,
                    err => {
                        error!("Failed to configure group: {err:?}");
                        AssignGroupNodeError::NodeFailure
                    }
                })?;

                Ok(())
            })
        })
        .await
    }

    /// Removes a node from a group. The node's servers in the group leave it and pick up the
    /// change on their next start. The node has to be removed from the group's subgroups first.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::NODES_MANAGE`].
    #[route("/{group_id}/nodes/{node_id}", method = DELETE)]
    #[error(group::{not_on_node, subgroups_on_node}, node::{not_found, failure}, auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn remove_group_node(
        &self,
        #[special] auth: Authentication,
        group_id: i32,
        node_id: Uuid,
    ) -> Result<(), _> {
        auth.require::<_, _, RemoveGroupNodeError>((), AdminPermissions::NODES_MANAGE)?;

        let node = self
            .node(node_id)
            .await
            .ok_or(RemoveGroupNodeError::NodeNotFound)?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let group = group_path(&mut **tx, group_id)
                    .await?
                    .ok_or(RemoveGroupNodeError::GroupNotOnNode)?;

                if group::subgroups_on_node(&mut **tx, group_id, node_id).await? {
                    return Err(RemoveGroupNodeError::GroupSubgroupsOnNode);
                }

                if !group::remove_node(&mut **tx, group_id, node_id).await? {
                    return Err(RemoveGroupNodeError::GroupNotOnNode);
                }

                node.delete_group(group.daemon_name).await.map_err(|err| {
                    error!("Failed to delete group: {err:?}");
                    RemoveGroupNodeError::NodeFailure
                })?;

                Ok(())
            })
        })
        .await
    }
}
