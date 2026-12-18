"use client";

import Link from "@/components/link";
import useSWR from "swr";
import { Eye, EyeOff, History, KeyRound } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { TablePagination } from "@/components/table-pagination";
import { PAGE_SIZE, toPage } from "@/hooks/use-paged-table";
import {
  listActivity,
  listProjectActivity,
  listServerActivity,
  updateActivity,
  type ListServerActivityResponse,
} from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { cn } from "@/lib/utils";

export type ActivityEntry = ListServerActivityResponse[number];

export type ActivityScope =
  | { kind: "server"; id: string }
  | { kind: "project"; id: string }
  | { kind: "admin" };

const PATH_KEYS = ["file", "directory", "link"] as const;

function propertyValue(value: unknown): string {
  if (value === null || value === undefined) return "";
  if (Array.isArray(value)) return value.map(propertyValue).join(", ");
  if (typeof value === "object") return JSON.stringify(value);
  return String(value);
}

function interpolationValues(entry: ActivityEntry) {
  const values: Record<string, string> = {};
  for (const [key, value] of Object.entries(entry.properties)) {
    values[key] = propertyValue(value);
  }
  const path = PATH_KEYS.map((key) => values[key]).find(Boolean);
  if (path && values.path === undefined) values.path = path;
  return values;
}

function eventKey(event: string) {
  return `activity:events.${event.replace(":", ".")}`;
}

async function fetchActivity(scope: ActivityScope, page: number) {
  const query = { page, limit: PAGE_SIZE };
  switch (scope.kind) {
    case "server":
      return toPage(
        await listServerActivity({ path: { server_id: scope.id }, query }),
      );
    case "project":
      return toPage(
        await listProjectActivity({ path: { project_id: scope.id }, query }),
      );
    case "admin":
      return toPage(await listActivity({ query }));
  }
}

function scopeKey(scope: ActivityScope) {
  return scope.kind === "admin" ? "admin" : `${scope.kind}:${scope.id}`;
}

export function ActivityLog({
  scope,
  canManage = false,
}: {
  scope: ActivityScope;
  canManage?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const [page, setPage] = useState(0);
  const [pending, setPending] = useState<number | null>(null);

  const { data, mutate } = useSWR(
    ["activity", scopeKey(scope), page],
    () => fetchActivity(scope, page),
    { keepPreviousData: true },
  );
  const rows = data?.items ?? [];
  const showScope = scope.kind === "admin";

  const toggleHidden = async (entry: ActivityEntry) => {
    setPending(entry.id);
    const response = await updateActivity({
      path: { activity_id: entry.id },
      body: { hidden: !entry.hidden },
    });
    setPending(null);
    if (response.error) {
      toast.error(
        apiErrorMessage(response.error, t("common:state.genericError")),
      );
      return;
    }
    toast.success(
      entry.hidden
        ? t("activity:table.shownSuccess")
        : t("activity:table.hiddenSuccess"),
    );
    void mutate();
  };

  const formatTime = (value: string) =>
    new Date(value).toLocaleString(i18n.language, {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });

  const columns = 3 + (showScope ? 1 : 0) + (canManage ? 1 : 0);

  return (
    <div className="space-y-4">
      <div className="overflow-hidden rounded-lg border border-muted">
        <Table>
          <TableHeader className="bg-muted/40">
            <TableRow>
              <TableHead>{t("activity:table.event")}</TableHead>
              {showScope ? (
                <TableHead>{t("activity:table.target")}</TableHead>
              ) : null}
              <TableHead>{t("activity:table.user")}</TableHead>
              <TableHead className="text-right">
                {t("activity:table.time")}
              </TableHead>
              {canManage ? <TableHead className="w-12" /> : null}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.length === 0 ? (
              <TableRow>
                <TableCell colSpan={columns} className="h-28">
                  <div className="flex flex-col items-center justify-center gap-2 text-center">
                    <History className="size-5 text-muted-foreground" />
                    <p className="text-sm font-medium">
                      {t("activity:table.emptyTitle")}
                    </p>
                    <p className="text-xs text-muted-foreground">
                      {t("activity:table.emptyDescription")}
                    </p>
                  </div>
                </TableCell>
              </TableRow>
            ) : (
              rows.map((entry) => (
                <TableRow
                  key={entry.id}
                  className={cn(entry.hidden && "opacity-60")}
                >
                  <TableCell className="max-w-xl whitespace-normal">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm break-all">
                        {t(eventKey(entry.event), {
                          ...interpolationValues(entry),
                          defaultValue: entry.event,
                        })}
                      </span>
                      {entry.hidden ? (
                        <Badge variant="outline">
                          {t("activity:table.hidden")}
                        </Badge>
                      ) : null}
                    </div>
                    <span className="font-mono text-xs text-muted-foreground">
                      {entry.event}
                    </span>
                  </TableCell>
                  {showScope ? (
                    <TableCell className="text-sm">
                      {entry.server ? (
                        <Link
                          href={`/admin/servers/${entry.server}`}
                          className="hover:underline"
                        >
                          {entry.server_name ?? entry.server}
                        </Link>
                      ) : (
                        <span className="font-mono text-xs">
                          {entry.project ?? "-"}
                        </span>
                      )}
                    </TableCell>
                  ) : null}
                  <TableCell>
                    <div className="flex items-center gap-2">
                      {entry.actor ? (
                        <>
                          <Avatar className="size-7 rounded-lg">
                            <AvatarImage
                              src={entry.actor.avatar_url}
                              alt={entry.actor.username}
                            />
                            <AvatarFallback className="rounded-lg">
                              {entry.actor.username.charAt(0).toUpperCase()}
                            </AvatarFallback>
                          </Avatar>
                          <div className="grid text-sm leading-tight">
                            <span className="truncate">
                              {entry.actor.username}
                            </span>
                            {entry.ip ? (
                              <span className="font-mono text-xs text-muted-foreground">
                                {entry.ip}
                              </span>
                            ) : null}
                          </div>
                        </>
                      ) : (
                        <span className="text-sm text-muted-foreground">
                          {t("activity:table.deletedUser")}
                        </span>
                      )}
                      {entry.api_key ? (
                        <Tooltip>
                          <TooltipTrigger
                            render={
                              <KeyRound className="size-3.5 shrink-0 text-muted-foreground" />
                            }
                          />
                          <TooltipContent>
                            {t("activity:table.viaApiKey")}
                          </TooltipContent>
                        </Tooltip>
                      ) : null}
                    </div>
                  </TableCell>
                  <TableCell className="text-right text-sm tabular-nums text-muted-foreground">
                    {formatTime(entry.created_at)}
                  </TableCell>
                  {canManage ? (
                    <TableCell className="text-right">
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <Button
                              variant="ghost"
                              size="sm"
                              disabled={pending === entry.id}
                              onClick={() => void toggleHidden(entry)}
                            />
                          }
                        >
                          {entry.hidden ? (
                            <Eye className="size-4" />
                          ) : (
                            <EyeOff className="size-4" />
                          )}
                        </TooltipTrigger>
                        <TooltipContent>
                          {entry.hidden
                            ? t("activity:table.show")
                            : t("activity:table.hide")}
                        </TooltipContent>
                      </Tooltip>
                    </TableCell>
                  ) : null}
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </div>
      <TablePagination
        page={page}
        totalPages={data?.totalPages ?? 1}
        total={data?.total ?? 0}
        onPageChange={setPage}
      />
    </div>
  );
}
