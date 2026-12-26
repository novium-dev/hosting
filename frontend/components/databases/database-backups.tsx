"use client";

import type { DatabaseAccess } from "@/lib/permissions";
import {
  CalendarClock,
  Download,
  Lock,
  LockOpen,
  MoreHorizontal,
  Pencil,
  Play,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { CronEditor } from "@/app/(app)/[slug]/servers/[server]/components/schedules/cron-editor";
import {
  DEFAULT_CRON,
  DEFAULT_RETENTION,
  RETENTION_FIELDS,
  localTimezone,
  retentionCeiling,
  timezones,
} from "@/app/(app)/[slug]/servers/[server]/components/schedules/utils";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useDatabaseBackups } from "@/hooks/use-shared-queries";
import {
  createDatabaseBackup,
  deleteDatabaseBackup,
  deleteDatabaseBackupJob,
  restoreDatabaseBackup,
  setDatabaseBackupJob,
  updateDatabaseBackup,
  type BackupRetention,
  type ListDatabaseBackupsResponses,
  type StoredBackup,
} from "@/lib/api";
import { client } from "@/lib/api/client.gen";
import { apiErrorMessage } from "@/lib/api-error";

type BackupList = ListDatabaseBackupsResponses[200];
type BackupJob = NonNullable<BackupList["job"]>;

type DatabaseRef = {
  uuid: string;
  name: string;
};

type JobBody = {
  enabled: boolean;
  cron: string;
  timezone: string;
  retention: BackupRetention;
};

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;

  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = units[0];
  for (let index = 1; index < units.length && value >= 1024; index += 1) {
    value /= 1024;
    unit = units[index];
  }

  return `${value.toFixed(2)} ${unit}`;
}

export function formatDate(value: number | string | null | undefined) {
  if (value === null || value === undefined) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date.toLocaleString();
}

export function DatabaseBackupSummary({
  projectId,
  instanceId,
  databaseId,
}: {
  projectId: string;
  instanceId: string;
  databaseId: string;
}) {
  const { t } = useTranslation();
  const { data } = useDatabaseBackups(projectId, instanceId, databaseId);

  if (!data) return <Skeleton className="mt-1 h-3 w-20" />;

  const parts = [
    data.running
      ? t(`project:databases.backups.running.${data.running}`)
      : data.backups.length === 0
        ? t("project:databases.backups.summary.none")
        : t("project:databases.backups.summary.count", {
            count: data.backups.length,
          }),
  ];
  if (data.job?.enabled) {
    parts.push(t("project:databases.backups.summary.scheduled"));
  }

  return (
    <span className="truncate text-xs text-muted-foreground">
      {parts.join(" · ")}
    </span>
  );
}

export function DatabaseBackups({
  projectId,
  instanceId,
  database,
  can,
}: {
  projectId: string;
  instanceId: string;
  database: DatabaseRef;
  can: DatabaseAccess;
}) {
  const { t } = useTranslation();
  const path = {
    project_id: projectId,
    instance_id: instanceId,
    database_id: database.uuid,
  };

  const { data, error, isLoading, mutate } = useDatabaseBackups(
    projectId,
    instanceId,
    database.uuid,
  );

  const [busy, setBusy] = useState(false);
  const [editingJob, setEditingJob] = useState(false);
  const [renaming, setRenaming] = useState<StoredBackup | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [pendingRestore, setPendingRestore] = useState<StoredBackup | null>(
    null,
  );
  const [pendingDelete, setPendingDelete] = useState<StoredBackup | null>(null);

  const run = async (
    operation: () => Promise<{ error?: unknown }>,
    success: string,
    failure: string,
  ) => {
    setBusy(true);
    try {
      const response = await operation();
      if (response.error) {
        toast.error(apiErrorMessage(response.error, failure));
        return false;
      }
      toast.success(success);
      await mutate();
      return true;
    } finally {
      setBusy(false);
    }
  };

  const toggleProtected = (backup: StoredBackup) =>
    void run(
      () =>
        updateDatabaseBackup({
          path: { ...path, backup_id: backup.time },
          query: { protected: !backup.protected },
        }),
      backup.protected
        ? t("project:databases.backups.unprotected")
        : t("project:databases.backups.protected"),
      t("project:databases.backups.updateError"),
    );

  const rename = async () => {
    if (!renaming) return;
    const renamed = await run(
      () =>
        updateDatabaseBackup({
          path: { ...path, backup_id: renaming.time },
          query: { name: renameValue.trim() },
        }),
      t("project:databases.backups.renamed"),
      t("project:databases.backups.updateError"),
    );
    if (renamed) setRenaming(null);
  };

  const downloadUrl = (backup: StoredBackup) =>
    client.buildUrl({
      baseUrl: client.getConfig().baseUrl,
      url: "/project/{project_id}/instances/{instance_id}/databases/{database_id}/backups/{backup_id}",
      path: { ...path, backup_id: backup.time },
    });

  if (isLoading) return <Skeleton className="h-40 w-full" />;
  if (error || !data) {
    return (
      <p className="text-sm text-destructive">
        {error instanceof Error
          ? error.message
          : t("project:databases.backups.loadError")}
      </p>
    );
  }

  const disabled = busy || Boolean(data.running);
  const job = data.job ?? null;
  const nextRun = formatDate(job?.next_run);

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center gap-3 rounded-lg bg-muted/50 px-3 py-2.5 text-sm">
        <CalendarClock className="size-4 shrink-0 text-muted-foreground" />
        <div className="min-w-0 flex-1">
          <p className="font-medium">
            {job
              ? job.enabled
                ? t("project:databases.backups.job.active")
                : t("project:databases.backups.job.paused")
              : t("project:databases.backups.job.none")}
          </p>
          {job ? (
            <p className="text-xs text-muted-foreground">
              {[
                job.enabled && nextRun
                  ? t("project:databases.backups.job.nextRun", {
                      date: nextRun,
                    })
                  : null,
                job.timezone,
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          ) : null}
          {job?.last_error ? (
            <p className="text-xs text-destructive">
              {t(`project:databases.backups.job.errors.${job.last_error}`)}
            </p>
          ) : null}
        </div>
        {can.BACKUP_SCHEDULE ? (
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => setEditingJob(true)}
          >
            {job
              ? t("common:actions.edit")
              : t("project:databases.backups.job.setUp")}
          </Button>
        ) : null}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <p className="text-sm font-medium">
            {t("project:databases.backups.heading")}
          </p>
          <span className="text-xs text-muted-foreground tabular-nums">
            {t("project:databases.backups.usage", {
              count: data.backups.length,
              limit: data.limit,
            })}
          </span>
          {data.running ? (
            <Badge variant="secondary">
              {t(`project:databases.backups.running.${data.running}`)}
            </Badge>
          ) : null}
        </div>
        {can.BACKUP_CREATE ? (
          <Button
            type="button"
            size="sm"
            disabled={disabled}
            loading={busy}
            onClick={() =>
              void run(
                () => createDatabaseBackup({ path }),
                t("project:databases.backups.created"),
                t("project:databases.backups.createError"),
              )
            }
          >
            <Play className="size-4" />
            {t("project:databases.backups.create")}
          </Button>
        ) : null}
      </div>

      {data.backups.length === 0 ? (
        <p className="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">
          {t("project:databases.backups.empty")}
        </p>
      ) : (
        <ul className="divide-y rounded-lg border">
          {data.backups.map((backup) => (
            <li key={backup.time} className="flex items-center gap-3 px-3 py-2">
              {backup.protected ? (
                <Lock
                  className="size-4 shrink-0 text-muted-foreground"
                  aria-label={t("project:databases.backups.protectedBadge")}
                />
              ) : (
                <span className="size-4 shrink-0" />
              )}
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm">
                  {backup.name ?? (
                    <span className="text-muted-foreground">
                      {t("project:databases.backups.unnamed")}
                    </span>
                  )}
                </p>
                <p className="text-xs text-muted-foreground">
                  {formatDate(backup.time)}
                </p>
              </div>
              <span className="text-xs whitespace-nowrap text-muted-foreground tabular-nums">
                {formatBytes(backup.size)}
              </span>
              <div className="flex items-center gap-1">
                {can.BACKUP_RESTORE ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    disabled={disabled}
                    aria-label={t("project:databases.backups.restore")}
                    onClick={() => setPendingRestore(backup)}
                  >
                    <RotateCcw className="size-4" />
                  </Button>
                ) : null}
                {can.BACKUP_DOWNLOAD ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={t("common:actions.download")}
                    render={<a href={downloadUrl(backup)} download />}
                  >
                    <Download className="size-4" />
                  </Button>
                ) : null}
                {can.BACKUP_MANAGE ? (
                  <DropdownMenu>
                    <DropdownMenuTrigger
                      render={
                        <Button
                          variant="ghost"
                          size="icon"
                          disabled={busy}
                          aria-label={t("project:databases.backups.more")}
                        />
                      }
                    >
                      <MoreHorizontal className="size-4" />
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      <DropdownMenuItem
                        onClick={() => {
                          setRenameValue(backup.name ?? "");
                          setRenaming(backup);
                        }}
                      >
                        <Pencil />
                        {t("project:databases.backups.rename")}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => toggleProtected(backup)}>
                        {backup.protected ? <LockOpen /> : <Lock />}
                        {backup.protected
                          ? t("project:databases.backups.unprotect")
                          : t("project:databases.backups.protect")}
                      </DropdownMenuItem>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        onClick={() => setPendingDelete(backup)}
                      >
                        <Trash2 />
                        {t("common:actions.delete")}
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                ) : null}
              </div>
            </li>
          ))}
        </ul>
      )}

      <Dialog open={editingJob} onOpenChange={setEditingJob}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>
              {t("project:databases.backups.job.title")}
            </DialogTitle>
            <DialogDescription>
              {t("project:databases.backups.job.description")}
            </DialogDescription>
          </DialogHeader>
          <BackupJobEditor
            key={JSON.stringify(job)}
            job={job}
            limit={data.limit}
            busy={busy}
            onSave={async (body) => {
              const saved = await run(
                () => setDatabaseBackupJob({ path, body }),
                t("project:databases.backups.job.saved"),
                t("project:databases.backups.job.saveError"),
              );
              if (saved) setEditingJob(false);
            }}
            onRemove={async () => {
              const removed = await run(
                () => deleteDatabaseBackupJob({ path }),
                t("project:databases.backups.job.removed"),
                t("project:databases.backups.job.removeError"),
              );
              if (removed) setEditingJob(false);
            }}
          />
        </DialogContent>
      </Dialog>

      <Dialog
        open={renaming !== null}
        onOpenChange={(open) => {
          if (!open) setRenaming(null);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("project:databases.backups.rename")}</DialogTitle>
          </DialogHeader>
          <div className="space-y-2">
            <Label htmlFor="backup-name">{t("common:labels.name")}</Label>
            <Input
              id="backup-name"
              value={renameValue}
              onChange={(event) => setRenameValue(event.target.value)}
              placeholder={t("project:databases.backups.namePlaceholder")}
            />
          </div>
          <DialogFooter>
            <Button type="button" loading={busy} onClick={() => void rename()}>
              {t("common:actions.save")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <AlertDialog
        open={pendingRestore !== null}
        onOpenChange={(open) => {
          if (!open) setPendingRestore(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("project:databases.backups.restoreTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("project:databases.backups.restoreDescription", {
                name: database.name,
                date: formatDate(pendingRestore?.time),
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:actions.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (!pendingRestore) return;
                const backupId = pendingRestore.time;
                setPendingRestore(null);
                void run(
                  () =>
                    restoreDatabaseBackup({
                      path: { ...path, backup_id: backupId },
                    }),
                  t("project:databases.backups.restoreStarted"),
                  t("project:databases.backups.restoreError"),
                );
              }}
            >
              {t("project:databases.backups.restore")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={pendingDelete !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("project:databases.backups.deleteTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("project:databases.backups.deleteDescription", {
                date: formatDate(pendingDelete?.time),
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:actions.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (!pendingDelete) return;
                const backupId = pendingDelete.time;
                setPendingDelete(null);
                void run(
                  () =>
                    deleteDatabaseBackup({
                      path: { ...path, backup_id: backupId },
                    }),
                  t("project:databases.backups.deleted"),
                  t("project:databases.backups.deleteError"),
                );
              }}
            >
              {t("common:actions.delete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function BackupJobEditor({
  job,
  limit,
  busy,
  onSave,
  onRemove,
}: {
  job: BackupJob | null;
  limit: number;
  busy: boolean;
  onSave: (body: JobBody) => Promise<void>;
  onRemove: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const [enabled, setEnabled] = useState(job?.enabled ?? true);
  const [cron, setCron] = useState(() => {
    if (!job) return DEFAULT_CRON;
    const fields = job.cron.trim().split(/\s+/);
    return fields.length === 5 ? ["0", ...fields] : fields;
  });
  const [timezone, setTimezone] = useState(job?.timezone ?? localTimezone());
  const [zones] = useState(timezones);
  const [retention, setRetention] = useState<BackupRetention>(
    job?.retention ?? {
      ...DEFAULT_RETENTION,
      keep_last: Math.min(DEFAULT_RETENTION.keep_last, limit),
    },
  );

  const ceiling = retentionCeiling(retention);
  const retentionValid = ceiling !== null && ceiling <= limit;
  const lastRun = formatDate(job?.last_run);

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex items-center justify-between gap-4">
        <Label htmlFor="backup-job-enabled">
          {t("project:databases.backups.job.enabled")}
        </Label>
        <Switch
          id="backup-job-enabled"
          checked={enabled}
          onCheckedChange={setEnabled}
        />
      </div>

      {lastRun ? (
        <p className="text-xs text-muted-foreground">
          {t("project:databases.backups.job.lastRun", { date: lastRun })}
        </p>
      ) : null}

      <CronEditor cron={cron} timezone={timezone} onChange={setCron} />

      <div className="flex flex-col gap-2">
        <Label htmlFor="backup-job-timezone">
          {t("servers:schedules.dialog.timezone")}
        </Label>
        <Select
          value={timezone}
          onValueChange={(value) => setTimezone(value ?? "")}
        >
          <SelectTrigger id="backup-job-timezone" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent className="max-h-72">
            {zones.map((zone) => (
              <SelectItem key={zone} value={zone}>
                {zone}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      <div className="flex flex-col gap-2">
        <p className="text-sm font-medium">
          {t("servers:schedules.retention.title")}
        </p>
        <p className="text-xs text-muted-foreground">
          {t("project:databases.backups.job.retentionDescription", { limit })}
        </p>
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
          {RETENTION_FIELDS.map((field) => (
            <div key={field} className="space-y-1">
              <Label
                htmlFor={`backup-job-${field}`}
                className="text-xs text-muted-foreground"
              >
                {t(`servers:schedules.retention.fields.${field}`)}
              </Label>
              <Input
                id={`backup-job-${field}`}
                type="number"
                min={0}
                className="h-8 tabular-nums"
                value={retention[field]}
                onChange={(event) =>
                  setRetention({
                    ...retention,
                    [field]: Math.max(0, Number(event.target.value) || 0),
                  })
                }
              />
            </div>
          ))}
        </div>
        {retentionValid ? null : (
          <p className="text-xs text-destructive">
            {t("project:databases.backups.job.retentionInvalid", { limit })}
          </p>
        )}
      </div>

      <DialogFooter>
        {job ? (
          <Button
            type="button"
            variant="outline"
            disabled={busy}
            onClick={() => void onRemove()}
          >
            {t("common:actions.remove")}
          </Button>
        ) : null}
        <Button
          type="button"
          disabled={busy || !retentionValid || timezone === ""}
          loading={busy}
          onClick={() =>
            void onSave({
              enabled,
              cron: cron.map((field) => field.trim()).join(" "),
              timezone,
              retention,
            })
          }
        >
          {t("common:actions.save")}
        </Button>
      </DialogFooter>
    </div>
  );
}
