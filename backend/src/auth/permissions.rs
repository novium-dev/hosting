use crate::auth::effective::EffectivePermissions;
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use crate::service::error_auth_permission_denied::FromAuthPermissionDenied;
use crate::service::error_project_not_found::FromProjectNotFound;
use crate::service::error_server_not_found::FromServerNotFound;
use bitflags::{Flags, bitflags};
use serde::{Deserialize, Serialize};

bitflags! {
    #[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Default)]
    #[repr(transparent)]
    pub struct ProjectPermissions: i64 {
        const VIEW = 1 << 0;
        const MEMBERS_VIEW = 1 << 1;
        const MEMBERS_MANAGE = 1 << 2;
        const SETTINGS_MANAGE = 1 << 3;
        const DOMAINS_MANAGE = 1 << 4;
    }

    #[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Default)]
    #[repr(transparent)]
    pub struct ServerPermissions: i64 {
        const POWER = 1 << 0;
        const TERMINAL_READ = 1 << 1;
        const TERMINAL_WRITE = 1 << 2;
        const BUILD_VIEW = 1 << 3;
        const BUILD_EDIT = 1 << 4;
        const FILES_READ = 1 << 5;
        const FILES_WRITE = 1 << 6;
        const BACKUP_VIEW = 1 << 7;
        const BACKUP_DOWNLOAD = 1 << 8;
        const BACKUP_CREATE = 1 << 9;
        const BACKUP_DELETE = 1 << 10;
        const BACKUP_RESTORE = 1 << 11;
        const NETWORK_VIEW = 1 << 12;
        const ROUTES_VIEW = 1 << 13;
        const ROUTES_MANAGE = 1 << 14;
        const SCHEDULE_VIEW = 1 << 15;
        const SCHEDULE_MANAGE = 1 << 16;
    }

    #[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Default)]
    #[repr(transparent)]
    pub struct DatabasePermissions: i64 {
        const VIEW = 1 << 0;
        const POWER = 1 << 1;
        const MANAGE = 1 << 2;
        const USERS_MANAGE = 1 << 3;
        const EXPORT = 1 << 4;
        const BACKUP_VIEW = 1 << 5;
        const BACKUP_CREATE = 1 << 6;
        const BACKUP_DOWNLOAD = 1 << 7;
        const BACKUP_RESTORE = 1 << 8;
        const BACKUP_MANAGE = 1 << 9;
        const BACKUP_SCHEDULE = 1 << 10;
    }

    #[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Default)]
    #[repr(transparent)]
    pub struct AdminPermissions: i64 {
        const SERVER_MANAGE = 1 << 0;
        const SERVER_SUSPEND = 1 << 1;
        const SERVER_DELETE = 1 << 2;
        const USER_VIEW = 1 << 3;
        const USER_MANAGE = 1 << 4;
        const API_KEYS_VIEW = 1 << 5;
        const API_KEYS_MANAGE = 1 << 6;
        const NODES_VIEW = 1 << 7;
        const NODES_MANAGE = 1 << 8;
        const BACKUP_STORAGE_SELECT = 1 << 9;
        const NETWORK_CREATE = 1 << 10;
        const NETWORK_DELETE = 1 << 11;
        const SERVER_DEPLOY = 1 << 12;
        const LIMITS_BYPASS = 1 << 13;
        const INSTANCE_RESTRICTIONS_BYPASS = 1 << 14;
        const DOMAINS_VIEW = 1 << 15;
        const DOMAINS_MANAGE = 1 << 16;
        const DATABASE_HOSTS_VIEW = 1 << 17;
        const DATABASE_HOSTS_MANAGE = 1 << 18;
        const INTEGRITY_VIEW = 1 << 19;
    }
}

pub trait PermissionSet: Flags + Copy + Default {
    const DEPENDENCIES: &'static [(Self, Self)];

    #[must_use]
    fn with_dependencies(mut self) -> Self {
        for &(permission, dependency) in Self::DEPENDENCIES {
            if self.contains(permission) {
                self.insert(dependency);
            }
        }
        self
    }

    fn grants(self, permission: Self) -> bool {
        self.contains(permission.with_dependencies())
    }
}

impl PermissionSet for ProjectPermissions {
    const DEPENDENCIES: &'static [(Self, Self)] = &[(Self::MEMBERS_MANAGE, Self::MEMBERS_VIEW)];

    fn with_dependencies(mut self) -> Self {
        for &(permission, dependency) in Self::DEPENDENCIES {
            if self.contains(permission) {
                self.insert(dependency);
            }
        }
        if !self.is_empty() {
            self.insert(Self::VIEW);
        }
        self
    }
}

impl PermissionSet for ServerPermissions {
    const DEPENDENCIES: &'static [(Self, Self)] = &[
        (Self::TERMINAL_WRITE, Self::TERMINAL_READ),
        (Self::BUILD_EDIT, Self::BUILD_VIEW),
        (Self::FILES_WRITE, Self::FILES_READ),
        (Self::BACKUP_DOWNLOAD, Self::BACKUP_VIEW),
        (Self::BACKUP_CREATE, Self::BACKUP_VIEW),
        (Self::BACKUP_DELETE, Self::BACKUP_VIEW),
        (Self::BACKUP_RESTORE, Self::BACKUP_VIEW),
        (Self::ROUTES_MANAGE, Self::ROUTES_VIEW),
        (Self::ROUTES_VIEW, Self::NETWORK_VIEW),
        (Self::SCHEDULE_MANAGE, Self::SCHEDULE_VIEW),
    ];
}

impl PermissionSet for DatabasePermissions {
    const DEPENDENCIES: &'static [(Self, Self)] = &[
        (Self::BACKUP_CREATE, Self::BACKUP_VIEW),
        (Self::BACKUP_DOWNLOAD, Self::BACKUP_VIEW),
        (Self::BACKUP_RESTORE, Self::BACKUP_VIEW),
        (Self::BACKUP_MANAGE, Self::BACKUP_VIEW),
        (Self::BACKUP_SCHEDULE, Self::BACKUP_VIEW),
    ];

    fn with_dependencies(mut self) -> Self {
        for &(permission, dependency) in Self::DEPENDENCIES {
            if self.contains(permission) {
                self.insert(dependency);
            }
        }
        if !self.is_empty() {
            self.insert(Self::VIEW);
        }
        self
    }
}

impl PermissionSet for AdminPermissions {
    const DEPENDENCIES: &'static [(Self, Self)] = &[
        (Self::USER_MANAGE, Self::USER_VIEW),
        (Self::API_KEYS_MANAGE, Self::API_KEYS_VIEW),
        (Self::NODES_MANAGE, Self::NODES_VIEW),
        (Self::DOMAINS_MANAGE, Self::DOMAINS_VIEW),
        (Self::DATABASE_HOSTS_MANAGE, Self::DATABASE_HOSTS_VIEW),
    ];
}

#[derive(Debug, Copy, Clone, Default, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Grant {
    #[serde(with = "bits")]
    #[schema(value_type = i64)]
    pub project: ProjectPermissions,
    #[serde(with = "bits")]
    #[schema(value_type = i64)]
    pub server: ServerPermissions,
    #[serde(with = "bits")]
    #[schema(value_type = i64)]
    pub database: DatabasePermissions,
    #[serde(with = "bits")]
    #[schema(value_type = i64)]
    pub admin: AdminPermissions,
}

impl Grant {
    pub const OWNER: Self = Self {
        project: ProjectPermissions::all(),
        server: ServerPermissions::all(),
        database: DatabasePermissions::all(),
        admin: AdminPermissions::empty(),
    };

    pub const fn from_db(project: i64, server: i64, database: i64, admin: i64) -> Self {
        Self {
            project: ProjectPermissions::from_bits_truncate(project),
            server: ServerPermissions::from_bits_truncate(server),
            database: DatabasePermissions::from_bits_truncate(database),
            admin: AdminPermissions::from_bits_truncate(admin),
        }
    }

    pub const fn member(project: i64, server: i64, database: i64) -> Self {
        Self::from_db(project, server, database, 0)
    }

    #[must_use]
    pub fn with_dependencies(self) -> Self {
        let mut project = self.project.with_dependencies();
        if !self.server.is_empty() || !self.database.is_empty() {
            project.insert(ProjectPermissions::VIEW);
        }
        Self {
            project,
            server: self.server.with_dependencies(),
            database: self.database.with_dependencies(),
            admin: self.admin.with_dependencies(),
        }
    }

    #[must_use]
    pub const fn project_scoped(self) -> Self {
        Self {
            project: self.project,
            server: self.server,
            database: self.database,
            admin: AdminPermissions::empty(),
        }
    }

    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            project: self.project | other.project,
            server: self.server | other.server,
            database: self.database | other.database,
            admin: self.admin | other.admin,
        }
    }

    #[must_use]
    pub fn intersection(self, other: Self) -> Self {
        Self {
            project: self.project & other.project,
            server: self.server & other.server,
            database: self.database & other.database,
            admin: self.admin & other.admin,
        }
    }

    pub const fn contains(self, other: Self) -> bool {
        self.project.contains(other.project)
            && self.server.contains(other.server)
            && self.database.contains(other.database)
            && self.admin.contains(other.admin)
    }
}

mod bits {
    use bitflags::Flags;
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub fn serialize<F: Flags<Bits = i64>, S: Serializer>(
        flags: &F,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(flags.bits())
    }

    pub fn deserialize<'de, F: Flags<Bits = i64>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<F, D::Error> {
        i64::deserialize(deserializer).map(F::from_bits_truncate)
    }
}

pub trait Resolve<S>: PermissionSet {
    fn resolve(scope: S, access: &EffectivePermissions) -> Self;
}

impl Resolve<ProjectId> for ProjectPermissions {
    fn resolve(project: ProjectId, access: &EffectivePermissions) -> Self {
        access.project(project).project
    }
}

impl Resolve<ServerId> for ProjectPermissions {
    fn resolve(server: ServerId, access: &EffectivePermissions) -> Self {
        access.server(server).project
    }
}

impl Resolve<ServerId> for ServerPermissions {
    fn resolve(server: ServerId, access: &EffectivePermissions) -> Self {
        let grant = access.server(server);
        if grant.project.contains(ProjectPermissions::VIEW) {
            grant.server
        } else {
            Self::empty()
        }
    }
}

impl Resolve<ProjectId> for DatabasePermissions {
    fn resolve(project: ProjectId, access: &EffectivePermissions) -> Self {
        let grant = access.project(project);
        if grant.project.contains(ProjectPermissions::VIEW) {
            grant.database
        } else {
            Self::empty()
        }
    }
}

impl Resolve<()> for AdminPermissions {
    fn resolve((): (), access: &EffectivePermissions) -> Self {
        access.admin()
    }
}

pub trait Scope<E>: Copy {
    fn denied(self, access: &EffectivePermissions) -> E;
}

impl<E: FromAuthPermissionDenied> Scope<E> for () {
    fn denied(self, _access: &EffectivePermissions) -> E {
        E::from()
    }
}

impl<E: FromAuthPermissionDenied + FromProjectNotFound> Scope<E> for ProjectId {
    fn denied(self, access: &EffectivePermissions) -> E {
        if access.has(self, ProjectPermissions::VIEW) {
            <E as FromAuthPermissionDenied>::from()
        } else {
            <E as FromProjectNotFound>::from()
        }
    }
}

impl<E: FromAuthPermissionDenied + FromServerNotFound> Scope<E> for ServerId {
    fn denied(self, access: &EffectivePermissions) -> E {
        if access.has(self, ProjectPermissions::VIEW) {
            <E as FromAuthPermissionDenied>::from()
        } else {
            <E as FromServerNotFound>::from()
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[repr(u8)]
pub enum Role {
    Admin = 2,
    Moderator = 1,
    User = 0,
}

impl TryFrom<u8> for Role {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::User),
            1 => Ok(Self::Moderator),
            2 => Ok(Self::Admin),
            _ => Err(()),
        }
    }
}

impl Role {
    pub fn from_db(value: i32) -> Option<Self> {
        Self::try_from(u8::try_from(value).ok()?).ok()
    }

    pub const fn grant(self) -> Grant {
        match self {
            Self::Admin => Grant {
                project: ProjectPermissions::all(),
                server: ServerPermissions::all(),
                database: DatabasePermissions::all(),
                admin: AdminPermissions::all(),
            },
            Self::Moderator => Grant {
                project: ProjectPermissions::all(),
                server: ServerPermissions::all(),
                database: DatabasePermissions::all(),
                admin: AdminPermissions::USER_VIEW.union(AdminPermissions::SERVER_SUSPEND),
            },
            Self::User => Grant {
                project: ProjectPermissions::empty(),
                server: ServerPermissions::empty(),
                database: DatabasePermissions::empty(),
                admin: AdminPermissions::empty(),
            },
        }
    }
}
