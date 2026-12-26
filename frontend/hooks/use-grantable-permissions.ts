import { authClient } from "@/lib/auth-client";
import { type Grant, mergeGrants } from "@/lib/permissions";

export function useGrantablePermissions(projectPermissions?: Grant) {
  const { data: session } = authClient.useSession();
  return mergeGrants(session?.user.permissions, projectPermissions);
}
