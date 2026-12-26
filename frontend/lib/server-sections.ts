import type { ComponentType } from "react";
import {
  Archive,
  CalendarClock,
  FolderTree,
  Network,
  PackageSearch,
  Settings,
  Stethoscope,
  TerminalSquare,
  Users,
  Wrench,
} from "lucide-react";

import { hasResourceSupport } from "@/lib/mod-browser/types";
import {
  type Grant,
  ProjectPermission,
  ServerPermission,
  hasServerPermission,
} from "@/lib/permissions";

export type ServerSection = {
  key: string;
  icon: ComponentType<{ className?: string }>;
  permission: number;
  requiresMinecraftResources?: boolean;
  requiresMinecraftServer?: boolean;
  requiresBackupSlots?: boolean;
};

export const SERVER_SECTIONS: ServerSection[] = [
  {
    key: "console",
    icon: TerminalSquare,
    permission: ServerPermission.TERMINAL_READ,
  },
  {
    key: "files",
    icon: FolderTree,
    permission: ServerPermission.FILES_READ,
  },
  {
    key: "backups",
    icon: Archive,
    permission: ServerPermission.BACKUP_VIEW,
    requiresBackupSlots: true,
  },
  {
    key: "mods",
    icon: PackageSearch,
    permission: ServerPermission.FILES_READ,
    requiresMinecraftResources: true,
  },
  {
    key: "players",
    icon: Users,
    permission: ProjectPermission.MEMBERS_VIEW,
    requiresMinecraftServer: true,
  },
  {
    key: "analysis",
    icon: Stethoscope,
    permission: ServerPermission.FILES_READ,
  },
  {
    key: "network",
    icon: Network,
    permission: ServerPermission.NETWORK_VIEW,
  },
  {
    key: "schedules",
    icon: CalendarClock,
    permission: ServerPermission.SCHEDULE_VIEW,
  },
  {
    key: "settings",
    icon: Settings,
    permission: ServerPermission.BUILD_VIEW,
  },
  {
    key: "startup",
    icon: Wrench,
    permission: ServerPermission.BUILD_VIEW,
  },
];

export function hasBackupSlots(
  backupLimit: number | null | undefined,
  canBypassLimits: boolean,
) {
  return backupLimit !== 0 || canBypassLimits;
}

export function getVisibleServerSections(
  permissions: Grant,
  features: string[],
  backupSlotsAvailable = true,
) {
  const isMinecraftServer = features.includes("minecraft_commands");

  return SERVER_SECTIONS.filter((entry) => {
    if (!hasServerPermission(permissions, entry.permission)) {
      return false;
    }

    if (entry.requiresBackupSlots && !backupSlotsAvailable) {
      return false;
    }

    if (entry.requiresMinecraftResources) {
      return hasResourceSupport(features);
    }

    if (entry.requiresMinecraftServer) {
      return isMinecraftServer;
    }

    return true;
  });
}

export function getActiveServerSection(
  sections: ServerSection[],
  section?: string[],
) {
  const value = section?.[0] ?? "console";
  const match = sections.find((entry) => entry.key === value);

  return match ?? sections[0] ?? SERVER_SECTIONS[0];
}

export function serverSectionHref(slug: string, server: string, key: string) {
  const base = `/${slug}/servers/${server}`;

  return key === "console" ? base : `${base}/${key}`;
}
