"use client";

import type { DatabaseAccess } from "@/lib/permissions";
import {
  createDatabaseAction,
  deleteDatabaseAction,
} from "@/actions/databases";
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
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import {
  DatabaseBackupSummary,
  DatabaseBackups,
  formatDate,
} from "@/components/databases/database-backups";
import {
  useInstanceDatabases,
  useInstanceUsers,
} from "@/hooks/use-shared-queries";
import { client } from "@/lib/api/client.gen";
import { cn } from "@/lib/utils";
import { useAction } from "@/lib/action-hooks";
import { type ListInstanceDatabasesResponses } from "@/lib/api";
import { Download, Plus, Table2, Trash2Icon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";

export type ProjectDatabase = ListInstanceDatabasesResponses[200][number];

export function InstanceDatabases({
  projectId,
  instanceId,
  can,
  onChanged,
}: {
  projectId: string;
  instanceId: string;
  can: DatabaseAccess;
  onChanged?: () => void;
}) {
  const { t } = useTranslation();
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [pendingDelete, setPendingDelete] = useState<ProjectDatabase | null>(
    null,
  );
  const [selectedId, setSelectedId] = useState<string | null>(null);

  const { data, error, isLoading, mutate } = useInstanceDatabases(
    projectId,
    instanceId,
  );

  const { data: users, mutate: mutateUsers } = useInstanceUsers(
    projectId,
    instanceId,
  );

  const accessSummary = (databaseId: string) => {
    const granted = (users ?? []).filter((user) =>
      user.grants.some((grant) => grant.database_uuid === databaseId),
    );
    return granted.length === 0
      ? t("project:databases.databasesCard.noUsers")
      : t("project:databases.databasesCard.users", {
          count: granted.length,
          names: granted.map((user) => user.username).join(", "),
        });
  };

  const exportUrl = (databaseId: string) =>
    client.buildUrl({
      baseUrl: client.getConfig().baseUrl,
      url: "/project/{project_id}/instances/{instance_id}/databases/{database_id}/export",
      path: {
        project_id: projectId,
        instance_id: instanceId,
        database_id: databaseId,
      },
    });

  const refresh = () => {
    void mutate();
    void mutateUsers();
    onChanged?.();
  };

  const create = useAction(createDatabaseAction, {
    onSuccess: () => {
      toast.success(t("project:databases.databasesCard.created"));
      setCreating(false);
      setName("");
      refresh();
    },
    onError: (result) => {
      toast.error(
        result.error.serverError ??
          t("project:databases.databasesCard.createError"),
      );
    },
  });

  const remove = useAction(deleteDatabaseAction, {
    onSuccess: () => {
      toast.success(t("project:databases.databasesCard.deleted"));
      setPendingDelete(null);
      refresh();
    },
    onError: (result) => {
      toast.error(
        result.error.serverError ??
          t("project:databases.databasesCard.deleteError"),
      );
    },
  });

  const selected =
    data?.find((database) => database.uuid === selectedId) ?? data?.[0] ?? null;

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader>
          <CardTitle>{t("common:nav.databases")}</CardTitle>
          <CardDescription>
            {t("project:databases.databasesCard.description")}
          </CardDescription>
        </CardHeader>

        <CardContent>
          {isLoading ? (
            <Skeleton className="h-64 w-full" />
          ) : error ? (
            <p className="text-sm text-destructive">
              {t("project:databases.databasesCard.loadError")}
            </p>
          ) : !data?.length || !selected ? (
            <div className="flex flex-col items-center gap-3 rounded-lg border border-dashed p-8 text-center">
              <Table2 className="size-5 text-muted-foreground" />
              <p className="text-sm font-medium">
                {t("project:databases.databasesCard.emptyTitle")}
              </p>
              {can.MANAGE ? (
                <Button type="button" onClick={() => setCreating(true)}>
                  <Plus className="size-4" />
                  {t("project:databases.databasesCard.createTrigger")}
                </Button>
              ) : null}
            </div>
          ) : (
            <div className="grid overflow-hidden rounded-lg border md:grid-cols-[14rem_minmax(0,1fr)]">
              <div className="flex flex-col gap-1 border-b p-2 md:border-r md:border-b-0">
                <div className="flex items-center justify-between px-2 pb-1">
                  <span className="text-xs font-medium text-muted-foreground">
                    {t("project:databases.databasesCard.count", {
                      count: data.length,
                    })}
                  </span>
                  {can.MANAGE ? (
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      onClick={() => setCreating(true)}
                      aria-label={t(
                        "project:databases.databasesCard.createTrigger",
                      )}
                    >
                      <Plus className="size-4" />
                    </Button>
                  ) : null}
                </div>
                {data.map((database) => (
                  <button
                    key={database.uuid}
                    type="button"
                    onClick={() => setSelectedId(database.uuid)}
                    aria-current={database.uuid === selected.uuid}
                    className={cn(
                      "flex min-w-0 flex-col items-start rounded-md px-2.5 py-2 text-left transition-colors hover:bg-muted/60",
                      database.uuid === selected.uuid && "bg-muted",
                    )}
                  >
                    <span className="w-full truncate font-mono text-sm">
                      {database.name}
                    </span>
                    <DatabaseBackupSummary
                      projectId={projectId}
                      instanceId={instanceId}
                      databaseId={database.uuid}
                    />
                  </button>
                ))}
              </div>

              <div className="flex min-w-0 flex-col gap-5 p-4">
                <div className="flex items-start gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-mono text-base font-medium">
                      {selected.name}
                    </p>
                    <p className="text-xs text-muted-foreground">
                      {[
                        t("project:databases.databasesCard.createdAt", {
                          date: formatDate(selected.created),
                        }),
                        accessSummary(selected.uuid),
                      ].join(" · ")}
                    </p>
                  </div>
                  {can.EXPORT ? (
                    <Button
                      variant="outline"
                      size="sm"
                      render={<a href={exportUrl(selected.uuid)} download />}
                    >
                      <Download className="size-4" />
                      {t("project:databases.databasesCard.export")}
                    </Button>
                  ) : null}
                  {can.MANAGE ? (
                    <Button
                      variant="ghost"
                      size="icon"
                      onClick={() => setPendingDelete(selected)}
                      aria-label={t(
                        "project:databases.databasesCard.deleteAriaLabel",
                      )}
                    >
                      <Trash2Icon className="size-4" />
                    </Button>
                  ) : null}
                </div>

                {can.BACKUP_VIEW ? (
                  <DatabaseBackups
                    key={selected.uuid}
                    projectId={projectId}
                    instanceId={instanceId}
                    database={selected}
                    can={can}
                  />
                ) : null}
              </div>
            </div>
          )}
        </CardContent>
      </Card>

      <Dialog open={creating} onOpenChange={setCreating}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {t("project:databases.databasesCard.createDialogTitle")}
            </DialogTitle>
            <DialogDescription>
              {t("project:databases.databasesCard.createDialogDescription")}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-2">
            <Label htmlFor="database-name">{t("common:labels.name")}</Label>
            <Input
              id="database-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={t("project:databases.databasesCard.namePlaceholder")}
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              disabled={name.trim() === ""}
              loading={create.isExecuting}
              onClick={() =>
                void create.executeAsync({ projectId, instanceId, name })
              }
            >
              {t("project:databases.databasesCard.createSubmit")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <AlertDialog
        open={pendingDelete !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("common:confirmDelete.title", { name: pendingDelete?.name })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {t("project:databases.databasesCard.deleteDescription")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:actions.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (!pendingDelete) return;
                void remove.executeAsync({
                  projectId,
                  instanceId,
                  databaseId: pendingDelete.uuid,
                });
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
