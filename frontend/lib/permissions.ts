import type { Grant } from "@/lib/api";

export type { Grant };

export type PermissionScope = "project" | "server" | "database" | "admin";

export const ProjectPermission = {
  VIEW: 1 << 0,
  MEMBERS_VIEW: 1 << 1,
  MEMBERS_MANAGE: 1 << 2,
  SETTINGS_MANAGE: 1 << 3,
  DOMAINS_MANAGE: 1 << 4,
} as const;

export const ServerPermission = {
  POWER: 1 << 0,
  TERMINAL_READ: 1 << 1,
  TERMINAL_WRITE: 1 << 2,
  BUILD_VIEW: 1 << 3,
  BUILD_EDIT: 1 << 4,
  FILES_READ: 1 << 5,
  FILES_WRITE: 1 << 6,
  BACKUP_VIEW: 1 << 7,
  BACKUP_DOWNLOAD: 1 << 8,
  BACKUP_CREATE: 1 << 9,
  BACKUP_DELETE: 1 << 10,
  BACKUP_RESTORE: 1 << 11,
  NETWORK_VIEW: 1 << 12,
  ROUTES_VIEW: 1 << 13,
  ROUTES_MANAGE: 1 << 14,
  SCHEDULE_VIEW: 1 << 15,
  SCHEDULE_MANAGE: 1 << 16,
} as const;

export const DatabasePermission = {
  VIEW: 1 << 0,
  POWER: 1 << 1,
  MANAGE: 1 << 2,
  USERS_MANAGE: 1 << 3,
  EXPORT: 1 << 4,
  BACKUP_VIEW: 1 << 5,
  BACKUP_CREATE: 1 << 6,
  BACKUP_DOWNLOAD: 1 << 7,
  BACKUP_RESTORE: 1 << 8,
  BACKUP_MANAGE: 1 << 9,
  BACKUP_SCHEDULE: 1 << 10,
} as const;

export const AdminPermission = {
  SERVER_MANAGE: 1 << 0,
  SERVER_SUSPEND: 1 << 1,
  SERVER_DELETE: 1 << 2,
  USER_VIEW: 1 << 3,
  USER_MANAGE: 1 << 4,
  API_KEYS_VIEW: 1 << 5,
  API_KEYS_MANAGE: 1 << 6,
  NODES_VIEW: 1 << 7,
  NODES_MANAGE: 1 << 8,
  BACKUP_STORAGE_SELECT: 1 << 9,
  NETWORK_CREATE: 1 << 10,
  NETWORK_DELETE: 1 << 11,
  SERVER_DEPLOY: 1 << 12,
  LIMITS_BYPASS: 1 << 13,
  INSTANCE_RESTRICTIONS_BYPASS: 1 << 14,
  DOMAINS_VIEW: 1 << 15,
  DOMAINS_MANAGE: 1 << 16,
  DATABASE_HOSTS_VIEW: 1 << 17,
  DATABASE_HOSTS_MANAGE: 1 << 18,
  INTEGRITY_VIEW: 1 << 19,
} as const;

const PERMISSIONS = {
  project: ProjectPermission,
  server: ServerPermission,
  database: DatabasePermission,
  admin: AdminPermission,
} as const;

const DEPENDENCIES: Record<
  PermissionScope,
  readonly (readonly [number, number])[]
> = {
  project: [[ProjectPermission.MEMBERS_MANAGE, ProjectPermission.MEMBERS_VIEW]],
  server: [
    [ServerPermission.TERMINAL_WRITE, ServerPermission.TERMINAL_READ],
    [ServerPermission.BUILD_EDIT, ServerPermission.BUILD_VIEW],
    [ServerPermission.FILES_WRITE, ServerPermission.FILES_READ],
    [ServerPermission.BACKUP_DOWNLOAD, ServerPermission.BACKUP_VIEW],
    [ServerPermission.BACKUP_CREATE, ServerPermission.BACKUP_VIEW],
    [ServerPermission.BACKUP_DELETE, ServerPermission.BACKUP_VIEW],
    [ServerPermission.BACKUP_RESTORE, ServerPermission.BACKUP_VIEW],
    [ServerPermission.ROUTES_MANAGE, ServerPermission.ROUTES_VIEW],
    [ServerPermission.ROUTES_VIEW, ServerPermission.NETWORK_VIEW],
    [ServerPermission.SCHEDULE_MANAGE, ServerPermission.SCHEDULE_VIEW],
  ],
  database: [
    [DatabasePermission.BACKUP_CREATE, DatabasePermission.BACKUP_VIEW],
    [DatabasePermission.BACKUP_DOWNLOAD, DatabasePermission.BACKUP_VIEW],
    [DatabasePermission.BACKUP_RESTORE, DatabasePermission.BACKUP_VIEW],
    [DatabasePermission.BACKUP_MANAGE, DatabasePermission.BACKUP_VIEW],
    [DatabasePermission.BACKUP_SCHEDULE, DatabasePermission.BACKUP_VIEW],
  ],
  admin: [
    [AdminPermission.USER_MANAGE, AdminPermission.USER_VIEW],
    [AdminPermission.API_KEYS_MANAGE, AdminPermission.API_KEYS_VIEW],
    [AdminPermission.NODES_MANAGE, AdminPermission.NODES_VIEW],
    [AdminPermission.DOMAINS_MANAGE, AdminPermission.DOMAINS_VIEW],
    [
      AdminPermission.DATABASE_HOSTS_MANAGE,
      AdminPermission.DATABASE_HOSTS_VIEW,
    ],
  ],
};

export const EMPTY_GRANT: Grant = {
  project: 0,
  server: 0,
  database: 0,
  admin: 0,
};

export function allPermissions(scope: PermissionScope) {
  return Object.values(PERMISSIONS[scope]).reduce((all, bit) => all | bit, 0);
}

function contains(bits: number, required: number) {
  return (bits & required) === required;
}

function expand(scope: PermissionScope, bits: number) {
  let result = bits;
  for (const [permission, dependency] of DEPENDENCIES[scope]) {
    if (contains(result, permission)) result |= dependency;
  }
  return result;
}

export function withDependencies(grant: Grant): Grant {
  let project = expand("project", grant.project);
  let database = expand("database", grant.database);
  if (database !== 0) database |= DatabasePermission.VIEW;
  if (project !== 0 || grant.server !== 0 || database !== 0) {
    project |= ProjectPermission.VIEW;
  }
  return {
    project,
    server: expand("server", grant.server),
    database,
    admin: expand("admin", grant.admin),
  };
}

export function hasPermission(
  grant: Grant | undefined,
  scope: PermissionScope,
  permission: number,
) {
  if (!grant) return false;
  const required =
    scope === "project" && permission !== ProjectPermission.VIEW
      ? expand(scope, permission) | ProjectPermission.VIEW
      : expand(scope, permission);
  return contains(grant[scope], required);
}

export function hasProjectPermission(
  grant: Grant | undefined,
  permission: number,
) {
  return hasPermission(grant, "project", permission);
}

export function hasServerPermission(
  grant: Grant | undefined,
  permission: number,
) {
  return (
    hasPermission(grant, "project", ProjectPermission.VIEW) &&
    hasPermission(grant, "server", permission)
  );
}

export function hasDatabasePermission(
  grant: Grant | undefined,
  permission: number,
) {
  return (
    hasPermission(grant, "project", ProjectPermission.VIEW) &&
    hasPermission(grant, "database", permission | DatabasePermission.VIEW)
  );
}

export type DatabaseAccess = Record<keyof typeof DatabasePermission, boolean>;

export function databaseAccess(grant: Grant | undefined): DatabaseAccess {
  return Object.fromEntries(
    Object.entries(DatabasePermission).map(([name, bit]) => [
      name,
      hasDatabasePermission(grant, bit),
    ]),
  ) as DatabaseAccess;
}

export function hasAdminPermission(
  grant: Grant | undefined,
  permission: number,
) {
  return hasPermission(grant, "admin", permission);
}

export function hasAnyAdminPermission(grant: Grant | undefined) {
  return (grant?.admin ?? 0) !== 0;
}

export function mergeGrants(...grants: (Grant | undefined)[]): Grant {
  return grants.reduce<Grant>(
    (total, grant) => ({
      project: total.project | (grant?.project ?? 0),
      server: total.server | (grant?.server ?? 0),
      database: total.database | (grant?.database ?? 0),
      admin: total.admin | (grant?.admin ?? 0),
    }),
    EMPTY_GRANT,
  );
}

export function intersectGrants(grant: Grant, mask: Grant): Grant {
  return {
    project: grant.project & mask.project,
    server: grant.server & mask.server,
    database: grant.database & mask.database,
    admin: grant.admin & mask.admin,
  };
}

export function grantContains(grant: Grant, other: Grant) {
  return (
    contains(grant.project, other.project) &&
    contains(grant.server, other.server) &&
    contains(grant.database, other.database) &&
    contains(grant.admin, other.admin)
  );
}

export function projectScoped(grant: Grant): Grant {
  return { ...grant, admin: 0 };
}

export type PermissionLevel =
  | "view"
  | "read"
  | "write"
  | "edit"
  | "manage"
  | "routes";

export type PermissionGroup = {
  scope: PermissionScope;
  id: string;
  levels: { name: string; level: PermissionLevel }[];
  extras: string[];
};

const group = (
  scope: PermissionScope,
  id: string,
  levels: [string, PermissionLevel][],
  extras: string[] = [],
): PermissionGroup => ({
  scope,
  id,
  levels: levels.map(([name, level]) => ({ name, level })),
  extras,
});

export const PERMISSION_GROUPS: PermissionGroup[] = [
  group("project", "project", [
    ["VIEW", "view"],
    ["SETTINGS_MANAGE", "manage"],
  ]),
  group("project", "members", [
    ["MEMBERS_VIEW", "view"],
    ["MEMBERS_MANAGE", "manage"],
  ]),
  group("project", "domains", [], ["DOMAINS_MANAGE"]),
  group("server", "power", [], ["POWER"]),
  group("server", "console", [
    ["TERMINAL_READ", "read"],
    ["TERMINAL_WRITE", "write"],
  ]),
  group("server", "startup", [
    ["BUILD_VIEW", "view"],
    ["BUILD_EDIT", "edit"],
  ]),
  group("server", "files", [
    ["FILES_READ", "read"],
    ["FILES_WRITE", "write"],
  ]),
  group(
    "server",
    "backups",
    [["BACKUP_VIEW", "view"]],
    ["BACKUP_DOWNLOAD", "BACKUP_CREATE", "BACKUP_RESTORE", "BACKUP_DELETE"],
  ),
  group("server", "network", [
    ["NETWORK_VIEW", "view"],
    ["ROUTES_VIEW", "routes"],
    ["ROUTES_MANAGE", "manage"],
  ]),
  group("server", "schedules", [
    ["SCHEDULE_VIEW", "view"],
    ["SCHEDULE_MANAGE", "manage"],
  ]),
  group("database", "databases", [
    ["VIEW", "view"],
    ["MANAGE", "manage"],
  ]),
  group("database", "power", [], ["POWER"]),
  group("database", "databaseUsers", [], ["USERS_MANAGE"]),
  group("database", "export", [], ["EXPORT"]),
  group(
    "database",
    "backups",
    [["BACKUP_VIEW", "view"]],
    [
      "BACKUP_DOWNLOAD",
      "BACKUP_CREATE",
      "BACKUP_RESTORE",
      "BACKUP_MANAGE",
      "BACKUP_SCHEDULE",
    ],
  ),
  group(
    "admin",
    "servers",
    [],
    ["SERVER_MANAGE", "SERVER_SUSPEND", "SERVER_DELETE", "SERVER_DEPLOY"],
  ),
  group("admin", "users", [
    ["USER_VIEW", "view"],
    ["USER_MANAGE", "manage"],
  ]),
  group("admin", "apiKeys", [
    ["API_KEYS_VIEW", "view"],
    ["API_KEYS_MANAGE", "manage"],
  ]),
  group("admin", "nodes", [
    ["NODES_VIEW", "view"],
    ["NODES_MANAGE", "manage"],
  ]),
  group("admin", "databaseHosts", [
    ["DATABASE_HOSTS_VIEW", "view"],
    ["DATABASE_HOSTS_MANAGE", "manage"],
  ]),
  group("admin", "routeDomains", [
    ["DOMAINS_VIEW", "view"],
    ["DOMAINS_MANAGE", "manage"],
  ]),
  group("admin", "diagnostics", [], ["INTEGRITY_VIEW"]),
  group(
    "admin",
    "storageNetwork",
    [],
    ["BACKUP_STORAGE_SELECT", "NETWORK_CREATE", "NETWORK_DELETE"],
  ),
  group(
    "admin",
    "limits",
    [],
    ["LIMITS_BYPASS", "INSTANCE_RESTRICTIONS_BYPASS"],
  ),
];

export function permissionBit(scope: PermissionScope, name: string) {
  return (PERMISSIONS[scope] as Record<string, number>)[name] ?? 0;
}

export function permissionLabelKey(scope: PermissionScope, name: string) {
  return `common:permissions.${scope}.${name}`;
}

function groupPermissions(group: PermissionGroup) {
  return [...group.levels.map((level) => level.name), ...group.extras];
}

export function groupBits(group: PermissionGroup) {
  return groupPermissions(group).reduce(
    (bits, name) => bits | permissionBit(group.scope, name),
    0,
  );
}

export function ladderBits(group: PermissionGroup, level: number) {
  return group.levels
    .slice(0, level + 1)
    .reduce((bits, { name }) => bits | permissionBit(group.scope, name), 0);
}

export function groupLevel(group: PermissionGroup, bits: number) {
  let level = -1;
  group.levels.forEach(({ name }, index) => {
    if (contains(bits, permissionBit(group.scope, name))) level = index;
  });
  return level;
}

export function setGroupLevel(
  grant: Grant,
  group: PermissionGroup,
  level: number,
): Grant {
  const cleared =
    grant[group.scope] &
    ~(level < 0
      ? groupBits(group)
      : ladderBits(group, group.levels.length - 1));
  return {
    ...grant,
    [group.scope]: level < 0 ? cleared : cleared | ladderBits(group, level),
  };
}

export function setGroupExtra(
  grant: Grant,
  group: PermissionGroup,
  name: string,
  on: boolean,
): Grant {
  const bit = permissionBit(group.scope, name);
  const base = on && group.levels.length > 0 ? ladderBits(group, 0) : 0;
  return {
    ...grant,
    [group.scope]: on
      ? grant[group.scope] | bit | base
      : grant[group.scope] & ~bit,
  };
}

export function impliedGrant(grant: Grant, group: PermissionGroup): Grant {
  return withDependencies({
    ...grant,
    [group.scope]: grant[group.scope] & ~groupBits(group),
  });
}

export function setScope(
  grant: Grant,
  scope: PermissionScope,
  bits: number,
  on: boolean,
): Grant {
  return { ...grant, [scope]: on ? grant[scope] | bits : grant[scope] & ~bits };
}

export function grantedPermissionKeys(
  grant: Grant,
  scopes: PermissionScope[] = ["project", "server", "database", "admin"],
) {
  const resolved = withDependencies(grant);
  return PERMISSION_GROUPS.filter((group) =>
    scopes.includes(group.scope),
  ).flatMap((group) =>
    groupPermissions(group)
      .filter((name) =>
        contains(resolved[group.scope], permissionBit(group.scope, name)),
      )
      .map((name) => permissionLabelKey(group.scope, name)),
  );
}
