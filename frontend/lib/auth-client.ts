import { checkProjectSlug, logout } from "@/lib/api";
import type { Grant } from "@/lib/api";
import { useSession } from "@/contexts/session-provider";
import { useProjectStore } from "@/stores/projects";
import { useSessionStore } from "@/stores/session";

// Matches the API base in lib/api-client.ts.
const apiBaseUrl = import.meta.env.VITE_API_URL || "/api";

export type AuthClientMember = {
  id: string;
  permissions: Grant;
  user: {
    id: string;
    name: string;
    email: string;
    image?: string | null;
  };
};

type FetchOptions = {
  onSuccess?: () => void;
  onError?: (error: { error: { message: string } }) => void;
};

export const authClient = {
  // Reads the shared session from context (fetched once by SessionProvider).
  useSession,

  signIn: {
    social: async (
      options: { provider?: string; callbackURL?: string },
      fetchOptions?: FetchOptions,
    ) => {
      const redirectUrl = new URL(
        options.callbackURL ?? "/",
        window.location.origin,
      ).toString();
      const url = new URL(
        `${apiBaseUrl}/auth/login/${options.provider}`,
        window.location.origin,
      );
      url.searchParams.set("redirect_url", redirectUrl);

      fetchOptions?.onSuccess?.();
      window.location.assign(url.toString());
    },

    // Dev-only shortcut. The route only exists when the backend is built with
    // the `auth_dev` feature; a missing route resolves to false so the caller
    // can surface it.
    dev: async (options: { callbackURL?: string } = {}) => {
      if (!import.meta.env.DEV) {
        return false;
      }

      const redirectUrl = new URL(
        options.callbackURL ?? "/",
        window.location.origin,
      ).toString();
      const url = new URL(
        `${apiBaseUrl}/auth/login/dev`,
        window.location.origin,
      );
      url.searchParams.set("redirect_url", redirectUrl);

      const response = await fetch(url, {
        credentials: "include",
        redirect: "manual",
      });

      if (response.type !== "opaqueredirect" && !response.ok) {
        return false;
      }

      window.location.assign(redirectUrl);
      return true;
    },
  },

  signOut: async ({ fetchOptions }: { fetchOptions?: FetchOptions } = {}) => {
    const response = await logout();
    if (response.error) {
      fetchOptions?.onError?.({
        error: { message: "Failed to sign out" },
      });
      return response;
    }
    // Clear the cached session and project data for the signed-out user.
    useSessionStore.getState().clear();
    useProjectStore.getState().clear();
    fetchOptions?.onSuccess?.();
    return response;
  },

  project: {
    // Returns `{ error }` where a truthy error means the slug is taken, matching
    // the shape the forms expect. Fails open on a request error (the backend
    // still enforces uniqueness on create/update).
    checkSlug: async ({ slug }: { slug: string }) => {
      const response = await checkProjectSlug({ query: { slug } });
      if (response.error) return { error: null };
      return { error: response.data ? { code: "SLUG_TAKEN" as const } : null };
    },
  },
};
