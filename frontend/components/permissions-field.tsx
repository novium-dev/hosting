import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Toggle } from "@/components/ui/toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  type Grant,
  PERMISSION_GROUPS,
  type PermissionGroup,
  type PermissionScope,
  allPermissions,
  groupBits,
  groupLevel,
  impliedGrant,
  ladderBits,
  permissionBit,
  permissionLabelKey,
  setGroupExtra,
  setGroupLevel,
  setScope,
  withDependencies,
} from "@/lib/permissions";
import { cn } from "@/lib/utils";
import {
  Activity,
  Archive,
  CalendarClock,
  Database,
  Download,
  FileText,
  FolderKanban,
  Gauge,
  Globe,
  HardDrive,
  KeyRound,
  Link,
  Lock,
  type LucideIcon,
  Network,
  Power,
  Server,
  ServerCog,
  Settings2,
  Terminal,
  UserCog,
  Users,
  Warehouse,
} from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";

const GROUP_ICONS: Record<string, LucideIcon> = {
  project: FolderKanban,
  members: Users,
  databases: Database,
  databaseUsers: Users,
  export: Download,
  domains: Globe,
  power: Power,
  console: Terminal,
  startup: Settings2,
  files: FileText,
  backups: Archive,
  network: Network,
  schedules: CalendarClock,
  servers: Server,
  users: UserCog,
  apiKeys: KeyRound,
  nodes: ServerCog,
  databaseHosts: HardDrive,
  routeDomains: Link,
  diagnostics: Activity,
  storageNetwork: Warehouse,
  limits: Gauge,
};

const PROJECT_SCOPES: PermissionScope[] = ["project", "server", "database"];

type Grantable = (scope: PermissionScope, bits: number) => boolean;

export function PermissionsField({
  value,
  onChange,
  disabled,
  grantable,
  scopes = PROJECT_SCOPES,
}: {
  value: Grant;
  onChange: (value: Grant) => void;
  disabled?: boolean;
  grantable?: Grant;
  scopes?: PermissionScope[];
}) {
  const { t } = useTranslation();
  const [selectedScope, setSelectedScope] = useState(scopes[0]);
  const scope = scopes.includes(selectedScope) ? selectedScope : scopes[0];

  const resolved = withDependencies(value);
  const canGrant: Grantable = (target, bits) =>
    !grantable || (grantable[target] & bits) === bits;
  const grantableBits = allPermissions(scope) & (grantable?.[scope] ?? -1);
  const activeGroups = (target: PermissionScope) =>
    PERMISSION_GROUPS.filter(
      (group) =>
        group.scope === target && (resolved[target] & groupBits(group)) !== 0,
    ).length;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        {scopes.length > 1 ? (
          <Tabs
            value={scope}
            onValueChange={(next) => setSelectedScope(next as PermissionScope)}
          >
            <TabsList>
              {scopes.map((target) => (
                <TabsTrigger key={target} value={target} className="gap-1.5">
                  {t(`common:permissions.scopes.${target}`)}
                  {activeGroups(target) > 0 ? (
                    <Badge variant="secondary" className="h-4 px-1.5">
                      {activeGroups(target)}
                    </Badge>
                  ) : null}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        ) : (
          <span />
        )}
        <div className="flex gap-1">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={disabled || grantableBits === 0}
            onClick={() =>
              onChange(setScope(value, scope, grantableBits, true))
            }
          >
            {t("common:actions.selectAll")}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={disabled || value[scope] === 0}
            onClick={() =>
              onChange(setScope(value, scope, allPermissions(scope), false))
            }
          >
            {t("common:actions.clear")}
          </Button>
        </div>
      </div>
      <div className="max-h-80 divide-y overflow-y-auto rounded-lg border">
        {PERMISSION_GROUPS.filter((group) => group.scope === scope).map(
          (group) => (
            <PermissionRow
              key={group.id}
              group={group}
              value={value}
              resolved={resolved}
              disabled={disabled}
              canGrant={canGrant}
              onChange={onChange}
            />
          ),
        )}
      </div>
    </div>
  );
}

function PermissionRow({
  group,
  value,
  resolved,
  disabled,
  canGrant,
  onChange,
}: {
  group: PermissionGroup;
  value: Grant;
  resolved: Grant;
  disabled?: boolean;
  canGrant: Grantable;
  onChange: (value: Grant) => void;
}) {
  const { t } = useTranslation();
  const Icon = GROUP_ICONS[group.id] ?? Lock;
  const bits = resolved[group.scope];
  const implied = impliedGrant(value, group)[group.scope];
  const level = groupLevel(group, bits);
  const minimum = groupLevel(group, implied);
  const hasLevels = group.levels.length > 0;
  const singleSwitch = !hasLevels && group.extras.length === 1;
  const showExtras =
    group.extras.length > 0 && !singleSwitch && (!hasLevels || level >= 0);
  const locked = !canGrant(group.scope, groupBits(group));
  const isSet = (name: string) =>
    (bits & permissionBit(group.scope, name)) !== 0;
  const isForced = (name: string) =>
    (implied & permissionBit(group.scope, name)) !== 0;
  const enabledExtras = group.extras.filter(isSet).length;

  const summary = hasLevels
    ? level >= 0
      ? t(permissionLabelKey(group.scope, group.levels[level].name))
      : t("common:permissions.noAccess")
    : singleSwitch
      ? t(permissionLabelKey(group.scope, group.extras[0]))
      : t("common:permissions.enabledCount", {
          count: enabledExtras,
          total: group.extras.length,
        });

  return (
    <div className="space-y-3 p-3">
      <div className="flex items-center gap-3">
        <div
          className={cn(
            "flex size-8 shrink-0 items-center justify-center rounded-md border",
            (bits & groupBits(group)) !== 0
              ? "bg-primary/10 text-primary"
              : "text-muted-foreground",
          )}
        >
          <Icon className="size-4" />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5 text-sm font-medium">
            {t(`common:permissions.groups.${group.id}`)}
            {locked ? (
              <Tooltip>
                <TooltipTrigger
                  render={<Lock className="size-3 text-muted-foreground" />}
                />
                <TooltipContent>
                  {t("common:permissions.notHeld")}
                </TooltipContent>
              </Tooltip>
            ) : null}
          </div>
          <p className="truncate text-xs text-muted-foreground">{summary}</p>
        </div>
        {hasLevels ? (
          <ToggleGroup
            variant="outline"
            size="sm"
            spacing={0}
            disabled={disabled}
            value={[String(level)]}
            onValueChange={(next) => {
              const selected = next[0];
              if (selected !== undefined) {
                onChange(setGroupLevel(value, group, Number(selected)));
              }
            }}
          >
            <ToggleGroupItem value="-1" disabled={minimum >= 0}>
              {t("common:permissions.levels.none")}
            </ToggleGroupItem>
            {group.levels.map(({ level: label }, index) => (
              <ToggleGroupItem
                key={label}
                value={String(index)}
                disabled={
                  index < minimum ||
                  !canGrant(group.scope, ladderBits(group, index))
                }
              >
                {t(`common:permissions.levels.${label}`)}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        ) : null}
        {singleSwitch ? (
          <Switch
            checked={isSet(group.extras[0])}
            disabled={
              disabled ||
              isForced(group.extras[0]) ||
              !canGrant(
                group.scope,
                permissionBit(group.scope, group.extras[0]),
              )
            }
            onCheckedChange={(checked) =>
              onChange(setGroupExtra(value, group, group.extras[0], checked))
            }
          />
        ) : null}
      </div>
      {showExtras ? (
        <div className="flex flex-wrap gap-1.5 pl-11">
          {group.extras.map((name) => (
            <Toggle
              key={name}
              variant="outline"
              size="sm"
              className="h-7 text-xs"
              pressed={isSet(name)}
              disabled={
                disabled ||
                isForced(name) ||
                !canGrant(group.scope, permissionBit(group.scope, name))
              }
              onPressedChange={(pressed) =>
                onChange(setGroupExtra(value, group, name, pressed))
              }
            >
              {t(permissionLabelKey(group.scope, name))}
            </Toggle>
          ))}
        </div>
      ) : null}
    </div>
  );
}
