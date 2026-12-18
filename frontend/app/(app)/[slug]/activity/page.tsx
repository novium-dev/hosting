import { useParams } from "react-router-dom";
import { useTranslation } from "react-i18next";

import { ActivityLog } from "@/components/activity/activity-log";
import { NotFoundView } from "@/components/not-found-view";
import { MainLayout } from "@/components/sidebar/main-layout";
import { useProject } from "@/hooks/use-project";
import { authClient } from "@/lib/auth-client";
import {
  hasManagementPermission,
  hasServerPermission,
  ManagementPermission,
  mergePermissions,
  ServerPermission,
} from "@/lib/permissions";

export default function ProjectActivityPage() {
  const { t } = useTranslation();
  const { slug } = useParams<{ slug: string }>();
  const { data: session } = authClient.useSession();
  const { data: project, isLoading } = useProject(slug);

  if (isLoading) return null;
  if (
    !project ||
    !hasServerPermission(
      project.permissions,
      ServerPermission.PROJECT_ACTIVITY_VIEW,
    )
  )
    return <NotFoundView />;

  const permissions = mergePermissions(
    session?.user.permissions ?? 0,
    project.permissions,
  );

  return (
    <MainLayout breadcrumbs={[{ label: t("activity:title") }]}>
      <div className="space-y-6">
        <div>
          <h1 className="text-xl font-semibold">{t("activity:title")}</h1>
          <p className="text-sm text-muted-foreground">
            {t("activity:projectDescription")}
          </p>
        </div>
        <ActivityLog
          scope={{ kind: "project", id: project.id }}
          canManage={hasManagementPermission(
            permissions,
            ManagementPermission.ACTIVITY_MANAGE,
          )}
        />
      </div>
    </MainLayout>
  );
}
