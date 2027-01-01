use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, ProjectPermissions, ServerPermissions};
use crate::db::group::node_in_group;
use crate::db::project;
use crate::db::project::ProjectId;
use crate::db::route;
use crate::db::server::ports::{self, NetworkProtocol, NewPort, PortChanges};
use crate::db::server::provision::ServerProvision;
use crate::db::server::{
    self as server, Server, ServerCustomization, ServerId, store_template_rel,
};
use crate::service::admin::server::server_admin_service_error::{
    AddPortError, ChangeServerTemplateError, CreateServerError, DeletePortError, DeleteServerError,
    MoveServerError, UpdatePortError,
};
use crate::service::error_node_failure::FromNodeFailure;
use crate::service::template::error_template_corrupted::FromTemplateCorrupted;
use crate::service::template::error_template_unavailable::FromTemplateUnavailable;
use crate::service::template::*;
use crate::service::*;
use crate::templates::{TemplateError, ThinTemplateError};
use crate::utils::name::display_name;
use crate::utils::server::{node_failure, port_environment_key};
use crate::utils::task::detached_transaction;
use core::ops::RangeInclusive;
use daemon_common::service::server::server_service_error::DeleteServerError as DaemonDeleteServerError;
use daemon_common::service::server::{
    ServerBuildPayload, ServerPortEntryPayload, ServerResourcePayload,
};
use serde::{Deserialize, Serialize};
use sqlx::{Connection as _, PgConnection};
use std::collections::{HashMap, HashSet};
use tracing::error;
use uuid::Uuid;
use zelus::service;

#[derive(Debug, Copy, Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct PortRange {
    pub(crate) start: u16,
    pub(crate) end: u16,
}

impl PortRange {
    fn checked(self, internal_port: u16) -> Option<RangeInclusive<u16>> {
        let fits =
            self.start <= self.end && internal_port.checked_add(self.end - self.start).is_some();
        fits.then_some(self.start..=self.end)
    }
}

#[service(path = "/admin/server", tag = "server", no_sdk)]
pub(crate) impl ServerAdminService for Backend {
    /// Creates a new server, optionally inside one of the node's resource groups.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::SERVER_MANAGE`].
    #[route("", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*],
        server::{not_found, storage_not_found},
        project::not_found,
        node::{not_found, failure},
        group::not_on_node,
        port::{invalid, not_allocated},
        template::{not_found, unavailable, corrupted, port_definition_unknown, input_invalid},
        input::name_invalid)]
    #[example("../examples/server.create.json")]
    async fn create_server(
        &self,
        #[special] auth: Authentication,
        name: String,
        node: Uuid,
        project: ProjectId,
        template: String,
        storage: String,
        resource: ServerResourcePayload,
        ports: HashMap<String, u16>,
        variables: HashMap<String, String>,
        internet_access: bool,
        backup_limit: Option<u32>,
        group: Option<i32>,
    ) -> Result<ServerId, _> {
        auth.require::<_, _, CreateServerError>((), AdminPermissions::SERVER_MANAGE)?;

        let name = display_name(&name).ok_or(CreateServerError::InputNameInvalid)?;

        if !project::exists(&*self.database, project).await? {
            return Err(CreateServerError::ProjectNotFound);
        }

        let nodes = self.nodes.read().await;
        let Some(node) = nodes.get(&node).cloned() else {
            return Err(CreateServerError::NodeNotFound);
        };
        drop(nodes);

        if let Some(group) = group
            && !node_in_group(&*self.database, node.id, group).await?
        {
            return Err(CreateServerError::GroupNotOnNode);
        }

        let Some(template) = self.templates.read().await.get(&template).cloned() else {
            return Err(CreateServerError::TemplateNotFound);
        };

        self.provision_server(ServerProvision {
            name,
            node,
            project,
            template,
            storage,
            resource,
            ports,
            variables,
            internet_access,
            backup_limit,
            group,
        })
        .await
    }

    /// Deletes a server
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_DELETE`].
    #[route("/{server_id}", method = DELETE)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], server::{not_found, unavailable}, node::failure)]
    async fn delete_server(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteServerError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, DeleteServerError>((), AdminPermissions::SERVER_DELETE)?;

        let routes = route::list_for_server(&*self.database, server_id).await?;

        let backend = self.clone();
        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let Some(server) = backend.resolve_server(&mut **tx, server_id).await? else {
                    return Err(DeleteServerError::ServerNotFound);
                };

                server::delete(&mut **tx, server_id)
                    .await
                    .inspect_err(|err| error!("Failed to delete server: {err:?}"))?;

                let deleted = server.node.delete_server(server.node_server_id).await;
                match deleted {
                    Ok(()) | Err(DaemonDeleteServerError::ServerNotFound) => {}
                    Err(DaemonDeleteServerError::ServerMutexLocked) => {
                        return Err(DeleteServerError::ServerUnavailable);
                    }
                    Err(
                        err @ (DaemonDeleteServerError::Communication(_)
                        | DaemonDeleteServerError::AuthInvalid
                        | DaemonDeleteServerError::DockerFailure
                        | DaemonDeleteServerError::SqlFailure),
                    ) => {
                        error!("Failed to delete server: {err:?}");
                        return Err(DeleteServerError::NodeFailure);
                    }
                }

                Ok::<_, DeleteServerError>(())
            })
        })
        .await?;

        self.deprovision_routes(&routes).await;

        Ok(())
    }

    /// Switches a server to a different template.
    ///
    /// The new template starts from its own defaults (optionally overridden by
    /// `variables`), so nothing of the old template's configuration carries
    /// over. The regenerated build is pushed to the node right away and takes
    /// effect the next time the server starts.
    ///
    /// Existing port allocations are kept as they are: the new template's port
    /// definitions usually differ, and guessing how the old ones map onto them
    /// would silently break the server. Review the ports afterwards.
    ///
    /// `backup` takes a full backup before anything is touched, and `wipe`
    /// deletes every file on the server — a switch that keeps the old world data
    /// around rarely produces a working server. Both are refused while the
    /// server is running, and the switch is abandoned if the backup fails, so a
    /// wipe never happens without the backup that was asked for.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_MANAGE`].
    /// Requires [`ServerPermissions::BACKUP_CREATE`] and a free backup slot to
    /// take a backup, and [`ServerPermissions::FILES_WRITE`] to wipe.
    #[route("/{server_id}/template", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*],
        server::{not_found, unavailable},
        node::failure,
        file::storage_unavailable,
        backup::{storage_unavailable, no_suitable_storage_found, limit_exceeded},
        template::{not_found, unavailable, corrupted, input_invalid})]
    async fn change_server_template(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        template: String,
        variables: Option<HashMap<String, String>>,
        backup: Option<bool>,
        wipe: Option<bool>,
    ) -> Result<(), _> {
        auth.require::<_, _, ChangeServerTemplateError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, ChangeServerTemplateError>((), AdminPermissions::SERVER_MANAGE)?;

        let backup = backup.unwrap_or_default();
        let wipe = wipe.unwrap_or_default();

        if backup {
            auth.require::<_, _, ChangeServerTemplateError>(
                server_id,
                ServerPermissions::BACKUP_CREATE,
            )?;
        }
        if wipe {
            auth.require::<_, _, ChangeServerTemplateError>(
                server_id,
                ServerPermissions::FILES_WRITE,
            )?;
        }

        let server = self
            .find_server::<ChangeServerTemplateError>(server_id)
            .await?;

        let Some(template) = self.templates.read().await.get(&template).cloned() else {
            return Err(ChangeServerTemplateError::TemplateNotFound);
        };

        if (backup || wipe) && server.is_running().await {
            return Err(ChangeServerTemplateError::ServerUnavailable);
        }

        let extra = template
            .default_extra(self.cache.clone())
            .await
            .map_err(ThinTemplateError::into::<ChangeServerTemplateError>)?;

        let extra = match variables {
            Some(variables) => template
                .variables_to_extra_validated(self.cache.clone(), extra, variables)
                .await
                .map_err(TemplateError::into::<ChangeServerTemplateError>)?
                .ok_or(ChangeServerTemplateError::TemplateInputInvalid)?,
            None => extra,
        };

        let mut build = template
            .extra_to_build_payload(self.cache.clone(), extra.clone())
            .await
            .map_err(TemplateError::into::<ChangeServerTemplateError>)?;

        build
            .environment
            .extend(self.port_environment(&*self.database, server_id).await?);

        let build = ServerCustomization {
            template: &*template,
            dockerfile: None,
            ..server.customization()
        }
        .apply(build);

        if backup {
            server
                .ensure_backup_slot::<ChangeServerTemplateError>(
                    auth.has((), AdminPermissions::LIMITS_BYPASS),
                )
                .await?;
            server
                .create_backup::<ChangeServerTemplateError>(None)
                .await?;
        }

        if wipe {
            server.wipe_files::<ChangeServerTemplateError>().await?;
        }

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                server::set_template(&mut **tx, server_id, template.id(), &extra)
                    .await
                    .inspect_err(|err| error!("Failed to store the new template: {err:?}"))?;

                store_template_rel(&mut **tx, server_id, template.rel()).await?;

                server
                    .node
                    .update_server(
                        server.node_server_id,
                        None,
                        Some(build),
                        None,
                        None,
                        None,
                        None,
                    )
                    .await
                    .map_err(node_failure::<_, ChangeServerTemplateError>(
                        "push the new template",
                    ))?;

                Ok(())
            })
        })
        .await
    }

    /// Moves a server into a different project.
    ///
    /// Access follows the project: members of the old project lose access to
    /// the server and members of the new one gain it, as do project-scoped API
    /// keys. Nothing on the node changes, so the server keeps running.
    ///
    /// The move is refused while the server has routes on a private domain
    /// that is not shared with the new project. Databases belong to projects,
    /// not servers, so credentials the server uses stay pointed at the old
    /// project's databases.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_MANAGE`].
    #[route("/{server_id}/project", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*],
        server::not_found,
        project::not_found <- [sql:foreign_key],
        route::domain_not_shared)]
    async fn move_server(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        project: ProjectId,
    ) -> Result<(), _> {
        auth.require::<_, _, MoveServerError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, MoveServerError>((), AdminPermissions::SERVER_MANAGE)?;

        let mut conn = self.database.acquire().await?;
        conn.transaction(|tx| {
            Box::pin(async move {
                let current = server::lock_project(&mut **tx, server_id)
                    .await?
                    .ok_or(MoveServerError::ServerNotFound)?;

                if current == project {
                    return Ok(());
                }

                if server::has_routes_outside(&mut **tx, server_id, project).await? {
                    return Err(MoveServerError::RouteDomainNotShared);
                }

                server::set_project(&mut **tx, server_id, project)
                    .await
                    .inspect_err(|err| error!("Failed to move server {server_id}: {err:?}"))?;

                Ok(())
            })
        })
        .await
    }

    /// Allocates a new port for the server.
    ///
    /// `http` marks the port as serving HTTP. Such a port stays a TCP port for the node,
    /// but it is the only kind of port a route (subdomain) can be created for.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_MANAGE`].
    #[route("/{server_id}/ports", method = PUT, raw)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*],
        server::{not_found, unavailable},
        node::failure,
        template::{unavailable, corrupted},
        port::{invalid, not_allocated})]
    async fn add_port(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        name: String,
        protocol: NetworkProtocol,
        internal_port: u16,
        external_port: PortRange,
        http: Option<bool>,
    ) -> Result<(), _> {
        auth.require::<_, _, AddPortError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, AddPortError>((), AdminPermissions::SERVER_MANAGE)?;

        let external = external_port
            .checked(internal_port)
            .ok_or(AddPortError::PortInvalid)?;

        let server = self.find_server::<AddPortError>(server_id).await?;
        let build = template_build::<AddPortError>(self, &server).await?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let node = server.node.id;
                if !ports::range_allocated(&mut **tx, node, protocol, &external).await? {
                    return Err(AddPortError::PortNotAllocated);
                }
                if ports::range_taken(&mut **tx, node, protocol, &external, None).await? {
                    return Err(AddPortError::PortInvalid);
                }

                ports::insert(
                    &mut **tx,
                    NewPort {
                        server: server.id,
                        host: server.node.default_host(),
                        name: &name,
                        protocol,
                        internal_port,
                        external_port: external,
                        bind: server.node.default_bind(),
                        http: http.unwrap_or(false) && protocol == NetworkProtocol::Tcp,
                    },
                )
                .await?;

                push_ports::<AddPortError>(tx, &server, build).await
            })
        })
        .await
    }

    /// Updates an existing port allocation for the server.
    ///
    /// Changing only `http` is a backend-side change and does not touch the node.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_MANAGE`].
    #[route("/{server_id}/ports/{port_id}", method = PATCH)]
    #[error(
    auth::{permission_denied, unreachable},
    db::failure <- [sql:*],
    cache::failure <- [redis:*],
    server::{not_found},
    node::failure,
    template::{unavailable, corrupted},
    port::{invalid, not_allocated, collision, name_locked}
)]
    async fn update_port(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        port_id: i32,
        name: Option<String>,
        protocol: Option<NetworkProtocol>,
        internal_port: Option<u16>,
        external_port: Option<PortRange>,
        host: Option<String>,
        bind: Option<String>,
        http: Option<bool>,
    ) -> Result<(), UpdatePortError> {
        auth.require::<_, _, UpdatePortError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, UpdatePortError>((), AdminPermissions::SERVER_MANAGE)?;

        let only_http = name.is_none()
            && protocol.is_none()
            && internal_port.is_none()
            && external_port.is_none()
            && host.is_none()
            && bind.is_none();
        if only_http {
            let Some(http) = http else {
                return Ok(());
            };
            return if ports::set_http(&*self.database, server_id, port_id, http).await? {
                Ok(())
            } else {
                Err(UpdatePortError::PortInvalid)
            };
        }

        let server = self.find_server::<UpdatePortError>(server_id).await?;
        let build = template_build::<UpdatePortError>(self, &server).await?;

        let locked_names: HashSet<String> = if name.is_some() {
            server
                .template
                .default_ports()
                .await
                .map_err(ThinTemplateError::into::<UpdatePortError>)?
                .into_keys()
                .collect()
        } else {
            HashSet::new()
        };

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                let current = ports::find(&mut **tx, server.id, port_id)
                    .await?
                    .ok_or(UpdatePortError::ServerNotFound)?;

                if name.as_ref().is_some_and(|name| *name != current.name)
                    && locked_names.contains(&current.name)
                {
                    return Err(UpdatePortError::PortNameLocked);
                }

                let new_protocol = protocol.unwrap_or(current.protocol);
                let range = external_port.unwrap_or_else(|| PortRange {
                    start: *current.external_port.start(),
                    end: *current.external_port.end(),
                });
                let external = range
                    .checked(internal_port.unwrap_or(current.internal_port))
                    .ok_or(UpdatePortError::PortInvalid)?;

                let node = server.node.id;
                if !ports::range_allocated(&mut **tx, node, new_protocol, &external).await? {
                    return Err(UpdatePortError::PortNotAllocated);
                }
                if ports::range_taken(&mut **tx, node, new_protocol, &external, Some(port_id))
                    .await?
                {
                    return Err(UpdatePortError::PortCollision);
                }

                let changes = PortChanges {
                    name,
                    protocol,
                    internal_port,
                    external_port: external_port.is_some().then_some(external),
                    host,
                    bind,
                    http: http.map(|http| http && new_protocol == NetworkProtocol::Tcp),
                };
                ports::update(&mut **tx, server.id, port_id, changes).await?;

                push_ports::<UpdatePortError>(tx, &server, build).await
            })
        })
        .await
    }

    /// Removes a port allocation from the server.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`] and [`AdminPermissions::SERVER_MANAGE`].
    #[route("/{server_id}/ports/{port_id}", method = DELETE)]
    #[error(
    auth::{permission_denied, unreachable},
    db::failure <- [sql:*],
    cache::failure <- [redis:*],
    server::{not_found},
    node::failure,
    template::{unavailable, corrupted}
)]
    async fn delete_port(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        port_id: i32,
    ) -> Result<(), DeletePortError> {
        auth.require::<_, _, DeletePortError>(server_id, ProjectPermissions::VIEW)?;
        auth.require::<_, _, DeletePortError>((), AdminPermissions::SERVER_MANAGE)?;

        let server = self.find_server::<DeletePortError>(server_id).await?;
        let build = template_build::<DeletePortError>(self, &server).await?;
        let routes = route::list_for_port(&*self.database, port_id).await?;

        detached_transaction(&self.database, move |tx| {
            Box::pin(async move {
                if !ports::delete(&mut **tx, server.id, port_id).await? {
                    return Err(DeletePortError::ServerNotFound);
                }
                push_ports::<DeletePortError>(tx, &server, build).await
            })
        })
        .await?;

        self.deprovision_routes(&routes).await;

        Ok(())
    }
}

async fn template_build<E>(backend: &Backend, server: &Server) -> Result<ServerBuildPayload, E>
where
    E: From<redis::RedisError> + FromTemplateCorrupted + FromTemplateUnavailable,
{
    server
        .template
        .extra_to_build_payload(backend.cache.clone(), server.template_extra.clone())
        .await
        .map_err(TemplateError::into::<E>)
}

async fn push_ports<E: From<sqlx::Error> + FromNodeFailure>(
    conn: &mut PgConnection,
    server: &Server,
    mut build: ServerBuildPayload,
) -> Result<(), E> {
    let mut entries = Vec::new();
    for port in ports::lock_bindings(&mut *conn, server.id).await? {
        build.environment.insert(
            port_environment_key(&port.name),
            port.internal_port.to_string(),
        );
        entries.extend(
            port.external_port
                .map(|external_port| ServerPortEntryPayload {
                    external_port,
                    internal_port: port.internal_port,
                    protocol: port.protocol.to_string(),
                    external_ip: port.bind.clone(),
                }),
        );
    }

    store_template_rel(&mut *conn, server.id, server.template.rel()).await?;

    server
        .node
        .update_server(
            server.node_server_id,
            None,
            Some(server.customization().apply(build)),
            Some(entries),
            None,
            None,
            None,
        )
        .await
        .map_err(node_failure("push the ports"))
}
