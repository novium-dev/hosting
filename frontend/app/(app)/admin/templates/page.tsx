import { NotFoundView } from "@/components/not-found-view";
import { authClient } from "@/lib/auth-client";
import { AdminPermission, hasAdminPermission } from "@/lib/permissions";
import { TemplatesView } from "./templates-view";

export default function AdminTemplatesPage() {
  const { data: session, isLoading } = authClient.useSession();

  if (isLoading) return null;

  if (
    !session ||
    !hasAdminPermission(session.user.permissions, AdminPermission.SERVER_MANAGE)
  ) {
    return <NotFoundView />;
  }

  return (
    <div className="flex flex-col gap-4 p-4 md:p-6">
      <TemplatesView />
    </div>
  );
}
