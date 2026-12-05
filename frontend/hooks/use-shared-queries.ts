import { apiErrorMessage } from "@/lib/api-error";
import useSWR, { type SWRConfiguration } from "swr";
import {
  availablePorts,
  listDatabaseHosts,
  listGroups,
  listDatabaseBackups,
  listInstanceDatabases,
  listInstanceUsers,
  listNodeGroups,
  listProjectDatabases,
  listProjectInstances,
  listRouteDomainsAdmin,
  listRoutes,
  serverInfo,
  templateInfo,
} from "@/lib/api";

export function useServerInfo(serverId: string | null | undefined) {
  return useSWR(serverId ? ["server-info", serverId] : null, ([, id]) =>
    serverInfo({ path: { server_id: id } }),
  );
}

export function serverRoutesKey(serverId: string) {
  return ["server-routes-list", serverId] as const;
}

export function useServerRoutes(serverId: string | null | undefined) {
  return useSWR(serverId ? serverRoutesKey(serverId) : null, async ([, id]) => {
    const response = await listRoutes({ path: { server_id: id } });
    if (response.error) {
      throw new Error(apiErrorMessage(response.error, "Failed to load routes"));
    }
    return response.data ?? [];
  });
}

export function useProjectInstances(
  projectId: string | null | undefined,
  config?: SWRConfiguration,
) {
  return useSWR(
    projectId ? ["project-instances", projectId] : null,
    async ([, id]) => {
      const response = await listProjectInstances({
        path: { project_id: id },
      });
      if (response.error) {
        throw new Error(
          apiErrorMessage(response.error, "Failed to load instances"),
        );
      }
      return response.data ?? [];
    },
    config,
  );
}

export function useProjectDatabases(
  projectId: string | null | undefined,
  config?: SWRConfiguration,
) {
  return useSWR(
    projectId ? ["project-databases", projectId] : null,
    async ([, id]) => {
      const response = await listProjectDatabases({
        path: { project_id: id },
      });
      if (response.error) {
        throw new Error(
          apiErrorMessage(response.error, "Failed to load databases"),
        );
      }
      return response.data ?? [];
    },
    config,
  );
}

export function useInstanceDatabases(projectId: string, instanceId: string) {
  return useSWR(
    ["instance-databases", projectId, instanceId],
    async ([, project, instance]) => {
      const response = await listInstanceDatabases({
        path: { project_id: project, instance_id: instance },
      });
      if (response.error) {
        throw new Error(
          apiErrorMessage(response.error, "Failed to load databases"),
        );
      }
      return response.data ?? [];
    },
  );
}

const BACKUP_RUNNING_REFRESH = 3000;

export function useDatabaseBackups(
  projectId: string,
  instanceId: string,
  databaseId: string,
) {
  return useSWR(
    ["database-backups", projectId, instanceId, databaseId],
    async ([, project, instance, database]) => {
      const response = await listDatabaseBackups({
        path: {
          project_id: project,
          instance_id: instance,
          database_id: database,
        },
      });
      if (response.error || !response.data) {
        throw new Error(
          apiErrorMessage(response.error, "Failed to load backups"),
        );
      }
      return response.data;
    },
    {
      refreshInterval: (latest) =>
        latest?.running ? BACKUP_RUNNING_REFRESH : 0,
    },
  );
}

export function useInstanceUsers(projectId: string, instanceId: string) {
  return useSWR(
    ["instance-users", projectId, instanceId],
    async ([, project, instance]) => {
      const response = await listInstanceUsers({
        path: { project_id: project, instance_id: instance },
      });
      if (response.error) {
        throw new Error(
          apiErrorMessage(response.error, "Failed to load users"),
        );
      }
      return response.data ?? [];
    },
  );
}

export function useDatabaseHosts(enabled: boolean) {
  return useSWR(enabled ? "admin/database-hosts" : null, async () => {
    const response = await listDatabaseHosts();
    return response.error ? [] : (response.data ?? []);
  });
}

export function useRouteDomains(enabled: boolean) {
  return useSWR(enabled ? "admin/route-domains" : null, async () => {
    const response = await listRouteDomainsAdmin();
    if (response.error) {
      throw new Error(
        apiErrorMessage(response.error, "Failed to load domains"),
      );
    }
    return response.data ?? [];
  });
}

export function useNodeGroups(nodeId: string, enabled = true) {
  return useSWR(
    enabled ? ["admin/node-groups", nodeId] : null,
    async ([, id]) => {
      const response = await listNodeGroups({ path: { node_id: id } });
      if (response.error || !response.data) {
        throw new Error("Failed to load node groups");
      }
      return response.data;
    },
  );
}

export function useGroups(enabled: boolean) {
  return useSWR(enabled ? "admin/groups" : null, async () => {
    const response = await listGroups();
    if (response.error || !response.data) {
      throw new Error("Failed to load groups");
    }
    return response.data;
  });
}

export function useTemplateInfo(template: string | null | undefined) {
  return useSWR(
    template ? ["template-info", template] : null,
    async ([, name]) => {
      const response = await templateInfo({ path: { template: name } });
      if (response.error || !response.data) {
        throw new Error("Failed to load template details");
      }
      return response.data;
    },
  );
}

export function useAvailablePorts(nodeId: string | null | undefined) {
  return useSWR(
    nodeId ? ["admin/available-ports", nodeId] : null,
    async ([, id]) => {
      const response = await availablePorts({ path: { node_id: id } });
      if (response.error || !response.data) {
        throw new Error("Failed to load available ports");
      }
      return response.data;
    },
  );
}
