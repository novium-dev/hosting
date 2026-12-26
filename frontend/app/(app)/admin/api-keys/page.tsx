import { NotFoundView } from "@/components/not-found-view";
import { authClient } from "@/lib/auth-client";
import { AdminPermission, hasAdminPermission } from "@/lib/permissions";
import { AdminApiKeysView } from "./api-keys-view";

export default function AdminApiKeysPage() {
  const { data: session, isLoading } = authClient.useSession();

  if (isLoading) return null;

  if (
    !session ||
    !hasAdminPermission(session.user.permissions, AdminPermission.API_KEYS_VIEW)
  ) {
    return <NotFoundView />;
  }

  return (
    <div className="flex flex-col gap-4 p-4 md:p-6">
      <AdminApiKeysView />
    </div>
  );
}
