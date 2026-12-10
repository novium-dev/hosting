import { useTranslation } from "react-i18next";

import { ActivityLog } from "@/components/activity/activity-log";
import { NotFoundView } from "@/components/not-found-view";
import { authClient } from "@/lib/auth-client";
import {
  hasManagementPermission,
  ManagementPermission,
} from "@/lib/permissions";

export default function AdminActivityPage() {
  const { t } = useTranslation();
  const { data: session, isLoading } = authClient.useSession();

  if (isLoading) return null;

  const permissions = session?.user.permissions ?? 0;
  if (!hasManagementPermission(permissions, ManagementPermission.ACTIVITY_VIEW))
    return <NotFoundView />;

  return (
    <div className="flex flex-col gap-4 p-4 md:p-6">
      <div>
        <h1 className="text-xl font-semibold">{t("activity:title")}</h1>
        <p className="text-sm text-muted-foreground">
          {t("activity:adminDescription")}
        </p>
      </div>
      <ActivityLog
        scope={{ kind: "admin" }}
        canManage={hasManagementPermission(
          permissions,
          ManagementPermission.ACTIVITY_MANAGE,
        )}
      />
    </div>
  );
}
