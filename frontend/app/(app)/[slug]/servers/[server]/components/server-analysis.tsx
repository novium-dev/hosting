"use client";

import { useState } from "react";
import useSWR from "swr";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  Info,
  OctagonAlert,
  Stethoscope,
} from "lucide-react";
import { toast } from "sonner";
import { useTranslation } from "react-i18next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Spinner } from "@/components/ui/spinner";
import {
  analyzeServer,
  serverAnalysis,
  type AnalysisFinding,
  type AnalysisSource,
  type FindingSeverity,
  type AnalyzeServerResponse,
} from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { captureConsoleHistory } from "@/lib/console-snapshot";
import { cn } from "@/lib/utils";

type ServerAnalysisResult = AnalyzeServerResponse;

const REFRESH_INTERVAL = 60_000;

const SEVERITY_STYLE: Record<
  FindingSeverity,
  { icon: typeof Info; iconClass: string; badgeClass: string }
> = {
  error: {
    icon: OctagonAlert,
    iconClass: "bg-red-500/10 text-red-600 dark:text-red-400",
    badgeClass: "border-red-500/40 text-red-600 dark:text-red-400",
  },
  warning: {
    icon: AlertTriangle,
    iconClass: "bg-amber-500/10 text-amber-600 dark:text-amber-400",
    badgeClass: "border-amber-500/40 text-amber-600 dark:text-amber-400",
  },
  info: {
    icon: Info,
    iconClass: "bg-sky-500/10 text-sky-600 dark:text-sky-400",
    badgeClass: "border-sky-500/40 text-sky-600 dark:text-sky-400",
  },
};

const SOURCE_STATUS_CLASS: Record<AnalysisSource["status"], string> = {
  analyzed: "text-emerald-600 dark:text-emerald-400",
  missing: "text-muted-foreground",
  too_large: "text-amber-600 dark:text-amber-400",
  failed: "text-red-600 dark:text-red-400",
};

function useServerAnalysis(serverId: string) {
  const { data, isLoading, mutate } = useSWR(
    serverId ? ["server-analysis", serverId] : null,
    () => serverAnalysis({ path: { server_id: serverId } }),
    { refreshInterval: REFRESH_INTERVAL },
  );

  const analysis: ServerAnalysisResult | null =
    data && !data.error ? (data.data ?? null) : null;

  return { analysis, isLoading, mutate };
}

function FindingCard({ finding }: Readonly<{ finding: AnalysisFinding }>) {
  const { t } = useTranslation();
  const style = SEVERITY_STYLE[finding.severity];
  const Icon = style.icon;
  const params = finding.params;
  const isMclogs = finding.code === "mclogs";

  const title = isMclogs
    ? (finding.title ?? t("servers:analysis.findings.mclogs.title"))
    : t(`servers:analysis.findings.${finding.code}.title`, params);
  const description = isMclogs
    ? null
    : t(`servers:analysis.findings.${finding.code}.description`, params);
  const source = finding.source ?? t("servers:analysis.sourceKinds.console");

  return (
    <div className="flex gap-4 rounded-lg border bg-card p-4">
      <div
        className={cn(
          "flex size-9 shrink-0 items-center justify-center rounded-md",
          style.iconClass,
        )}
      >
        <Icon className="size-5" />
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <p className="font-medium break-words">{title}</p>
          <div className="flex items-center gap-2">
            {finding.count > 1 ? (
              <Badge variant="secondary">
                {t("servers:analysis.occurrences", { count: finding.count })}
              </Badge>
            ) : null}
            <Badge variant="outline" className={style.badgeClass}>
              {t(`servers:analysis.severity.${finding.severity}`)}
            </Badge>
          </div>
        </div>

        {description ? (
          <p className="text-sm text-muted-foreground">{description}</p>
        ) : null}

        {finding.solutions.length > 0 ? (
          <div className="flex flex-col gap-1">
            <p className="text-sm font-medium">
              {t("servers:analysis.solutions")}
            </p>
            <ul className="list-disc space-y-1 pl-5 text-sm text-muted-foreground">
              {finding.solutions.map((solution) => (
                <li key={solution}>{solution}</li>
              ))}
            </ul>
          </div>
        ) : null}

        {finding.lines.length > 0 ? (
          <pre className="max-h-48 overflow-auto rounded-md bg-muted/60 p-3 font-mono text-xs leading-relaxed">
            {finding.lines.map((line) => (
              <div
                key={`${line.number}-${line.content}`}
                className="flex gap-3"
              >
                <span className="text-muted-foreground select-none tabular-nums">
                  {line.number}
                </span>
                <span className="whitespace-pre-wrap break-all">
                  {line.content}
                </span>
              </div>
            ))}
          </pre>
        ) : null}

        <div className="flex flex-wrap items-center gap-3">
          <code className="font-mono text-xs text-muted-foreground break-all">
            {source}
          </code>
          {params.url ? (
            <Button
              variant="link"
              size="sm"
              className="h-auto p-0"
              render={<a href={params.url} target="_blank" rel="noreferrer" />}
              nativeButton={false}
            >
              <ExternalLink className="size-3.5" />
              {t("servers:analysis.viewOnModrinth")}
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

export function ServerAnalysis({
  serverId,
  canReadConsole,
}: Readonly<{ serverId: string; canReadConsole: boolean }>) {
  const { t, i18n } = useTranslation();
  const { analysis, isLoading, mutate } = useServerAnalysis(serverId);
  const [running, setRunning] = useState(false);

  const run = async () => {
    setRunning(true);
    try {
      const history = canReadConsole
        ? await captureConsoleHistory(serverId).catch(() => null)
        : null;
      const response = await analyzeServer({
        path: { server_id: serverId },
        body: { console: history },
      });

      if (response.error || !response.data) {
        toast.error(
          apiErrorMessage(response.error, t("servers:analysis.toasts.failed")),
        );
        return;
      }

      await mutate();
    } catch {
      toast.error(t("servers:analysis.toasts.failed"));
    } finally {
      setRunning(false);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-4">
          <div className="flex flex-col gap-1.5">
            <CardTitle className="flex items-center gap-2">
              <Stethoscope className="size-5" />
              {t("servers:analysis.title")}
            </CardTitle>
            <CardDescription>
              {t("servers:analysis.description")}
            </CardDescription>
            <p className="text-xs text-muted-foreground">
              {t("servers:analysis.privacyNotice")}
            </p>
          </div>
          <Button onClick={run} disabled={running}>
            {running ? <Spinner /> : <Stethoscope className="size-4" />}
            {running
              ? t("servers:analysis.running")
              : analysis
                ? t("servers:analysis.rerun")
                : t("servers:analysis.run")}
          </Button>
        </CardHeader>
        {analysis ? (
          <CardContent className="flex flex-col gap-3">
            <p className="text-xs text-muted-foreground">
              {t(`servers:analysis.analyzedAt.${analysis.trigger}`, {
                time: new Date(analysis.analyzed_at).toLocaleString(
                  i18n.language,
                ),
              })}
            </p>
            {analysis.details.length > 0 ? (
              <div className="flex flex-wrap gap-2">
                {analysis.details.map((detail) => (
                  <Badge key={detail.label} variant="outline">
                    <span className="text-muted-foreground">
                      {detail.label}:
                    </span>
                    {detail.value}
                  </Badge>
                ))}
              </div>
            ) : null}
          </CardContent>
        ) : null}
      </Card>

      {isLoading ? null : !analysis ? (
        <Card className="border-dashed">
          <CardHeader>
            <CardTitle className="text-base">
              {t("servers:analysis.empty.title")}
            </CardTitle>
            <CardDescription>
              {t("servers:analysis.empty.description")}
            </CardDescription>
          </CardHeader>
        </Card>
      ) : analysis.findings.length === 0 ? (
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              <CheckCircle2 className="size-5 text-emerald-600 dark:text-emerald-400" />
              {t("servers:analysis.healthy.title")}
            </CardTitle>
            <CardDescription>
              {t("servers:analysis.healthy.description")}
            </CardDescription>
          </CardHeader>
        </Card>
      ) : (
        <div className="flex flex-col gap-3">
          {analysis.findings.map((finding, index) => (
            <FindingCard
              key={`${finding.code}-${finding.source ?? ""}-${index}`}
              finding={finding}
            />
          ))}
        </div>
      )}

      {analysis && analysis.sources.length > 0 ? (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">
              {t("servers:analysis.checked")}
            </CardTitle>
          </CardHeader>
          <CardContent>
            <ul className="flex flex-col gap-2 text-sm">
              {analysis.sources.map((source, index) => (
                <li
                  key={`${source.kind}-${source.path ?? ""}-${index}`}
                  className="flex flex-wrap items-center justify-between gap-2"
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span>
                      {t(`servers:analysis.sourceKinds.${source.kind}`)}
                    </span>
                    {source.path ? (
                      <code className="font-mono text-xs text-muted-foreground break-all">
                        {source.path}
                      </code>
                    ) : null}
                  </span>
                  <span className={SOURCE_STATUS_CLASS[source.status]}>
                    {t(`servers:analysis.sourceStatus.${source.status}`)}
                  </span>
                </li>
              ))}
            </ul>
          </CardContent>
        </Card>
      ) : null}
    </div>
  );
}
