use crate::auth::permissions::{AdminPermissions, Grant, ProjectPermissions, Resolve, Role, Scope};
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use core::ops::Deref;
use sqlx::{PgConnection, query, query_scalar};
use std::collections::HashMap;
use tracing::error;

#[derive(Debug, Default)]
pub struct Visibility {
    pub all_except: bool,
    pub ids: Vec<String>,
}

#[derive(Debug, Copy, Clone)]
struct ServerAccess {
    project: ProjectId,
    grant: Grant,
}

#[derive(Debug, Default)]
pub struct EffectivePermissions {
    global: Grant,
    projects: HashMap<ProjectId, Grant>,
    servers: HashMap<ServerId, ServerAccess>,
}

impl EffectivePermissions {
    pub fn permissions<P: Resolve<S>, S>(&self, scope: S) -> P {
        P::resolve(scope, self)
    }

    pub fn has<P: Resolve<S>, S>(&self, scope: S, permission: P) -> bool {
        self.permissions::<P, S>(scope).grants(permission)
    }

    pub fn require<P: Resolve<S>, S: Scope<E>, E>(&self, scope: S, permission: P) -> Result<(), E> {
        if self.has(scope, permission) {
            Ok(())
        } else {
            Err(scope.denied(self))
        }
    }

    pub const fn global(&self) -> Grant {
        self.global
    }

    pub(crate) const fn admin(&self) -> AdminPermissions {
        self.global.admin
    }

    pub fn project(&self, project: ProjectId) -> Grant {
        self.projects
            .get(&project)
            .copied()
            .unwrap_or_default()
            .union(self.global)
            .project_scoped()
    }

    pub fn ceiling(&self, project: Option<ProjectId>) -> Grant {
        project.map_or_else(|| self.global(), |project| self.project(project))
    }

    pub fn grantable(&self, project: Option<ProjectId>, requested: Grant) -> Option<Grant> {
        let requested = if project.is_some() {
            requested.with_dependencies().project_scoped()
        } else {
            requested.with_dependencies()
        };
        self.ceiling(project)
            .contains(requested)
            .then_some(requested)
    }

    pub(crate) fn server(&self, server: ServerId) -> Grant {
        self.servers
            .get(&server)
            .map_or_else(|| self.global.project_scoped(), |access| access.grant)
    }

    pub fn visible_projects(&self, members_only: bool) -> Visibility {
        let all_except = !members_only && self.global.project.contains(ProjectPermissions::VIEW);
        let ids = self
            .projects
            .keys()
            .filter(|&&id| {
                self.project(id).project.contains(ProjectPermissions::VIEW) != all_except
            })
            .map(ToString::to_string)
            .collect();
        Visibility { all_except, ids }
    }

    pub fn visible_servers(&self) -> Visibility {
        let all_except = self.global.project.contains(ProjectPermissions::VIEW);
        let ids = self
            .servers
            .iter()
            .filter(|&(_, access)| {
                access.grant.project.contains(ProjectPermissions::VIEW) != all_except
            })
            .map(|(id, _)| id.to_string())
            .collect();
        Visibility { all_except, ids }
    }

    pub async fn load(
        conn: &mut PgConnection,
        id: i32,
        role: Option<Role>,
    ) -> Result<Self, sqlx::Error> {
        let global = role.map_or_default(Role::grant);

        let owned_projects = query_scalar!(
            r#"SELECT id AS "id: ProjectId" FROM projects WHERE owner = $1"#,
            &id
        )
        .fetch_all(&mut *conn)
        .await
        .inspect_err(|err| error!("Unable to fetch owned projects for user {id}: {err:?}"))?;

        let mut projects: HashMap<ProjectId, Grant> = query!(
            r#"SELECT project AS "project: ProjectId", project_permissions, server_permissions, database_permissions
             FROM project_users
             WHERE "user" = $1
               AND (expires_at IS NULL OR expires_at > now())"#,
            &id
        )
        .fetch_all(&mut *conn)
        .await
        .inspect_err(|err| error!("Unable to fetch project permissions for user {id}: {err:?}"))?
        .into_iter()
        .map(|record| {
            (
                record.project,
                Grant::member(
                    record.project_permissions,
                    record.server_permissions,
                    record.database_permissions,
                ),
            )
        })
        .collect();
        projects.extend(owned_projects.into_iter().map(|id| (id, Grant::OWNER)));

        let server_records = query!(
            r#"SELECT
                servers.id AS "server: ServerId",
                servers.project AS "project: ProjectId",
                servers.suspended AS "suspended: bool",
                nodes.maintenance AS "maintenance: bool"
             FROM servers
             JOIN nodes ON nodes.id = servers.node
             JOIN projects ON projects.id = servers.project
             LEFT JOIN project_users
                ON project_users.project = servers.project
                AND project_users."user" = $1
                AND (project_users.expires_at IS NULL OR project_users.expires_at > now())
             WHERE projects.owner = $2
                OR project_users."user" IS NOT NULL
                OR $3"#,
            &id,
            &id,
            global.project.contains(ProjectPermissions::VIEW),
        )
        .fetch_all(&mut *conn)
        .await
        .inspect_err(|err| error!("Unable to fetch server permissions for user {id}: {err:?}"))?;

        let mut access = Self {
            global,
            projects,
            servers: HashMap::new(),
        };

        for record in server_records {
            let locked = (record.suspended
                && !global.admin.contains(AdminPermissions::SERVER_SUSPEND))
                || (record.maintenance && !global.admin.contains(AdminPermissions::SERVER_MANAGE));

            let grant = if locked {
                Grant {
                    project: ProjectPermissions::VIEW,
                    ..Grant::default()
                }
            } else {
                access.project(record.project)
            };

            if grant.project.contains(ProjectPermissions::VIEW) {
                access.servers.insert(
                    record.server,
                    ServerAccess {
                        project: record.project,
                        grant,
                    },
                );
            }
        }

        Ok(access)
    }

    #[must_use]
    pub fn masked(self, mask: Grant, project: Option<ProjectId>) -> Self {
        let servers = self
            .servers
            .iter()
            .filter(|(_, access)| project.is_none_or(|project| access.project == project))
            .map(|(&id, &access)| {
                (
                    id,
                    ServerAccess {
                        project: access.project,
                        grant: access.grant.intersection(mask),
                    },
                )
            })
            .collect();

        let Some(project) = project else {
            return Self {
                global: self.global.intersection(mask),
                projects: self
                    .projects
                    .into_iter()
                    .map(|(id, grant)| (id, grant.intersection(mask)))
                    .collect(),
                servers,
            };
        };

        Self {
            global: Grant::default(),
            projects: HashMap::from([(project, self.project(project).intersection(mask))]),
            servers,
        }
    }
}

#[derive(Debug)]
pub struct UserAccess {
    pub user: i32,
    access: EffectivePermissions,
}

impl Deref for UserAccess {
    type Target = EffectivePermissions;

    fn deref(&self) -> &Self::Target {
        &self.access
    }
}

impl UserAccess {
    pub async fn load(conn: &mut PgConnection, user: i32, role: i32) -> Result<Self, sqlx::Error> {
        let access = EffectivePermissions::load(conn, user, Role::from_db(role)).await?;
        Ok(Self { user, access })
    }

    #[must_use]
    pub fn masked(self, mask: Grant, project: Option<ProjectId>) -> Self {
        Self {
            user: self.user,
            access: self.access.masked(mask, project),
        }
    }
}
