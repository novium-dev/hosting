"use client";

import { VenetianMask, X } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Switch } from "@/components/ui/switch";
import { setIncognito } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { authClient } from "@/lib/auth-client";
import {
  hasManagementPermission,
  ManagementPermission,
} from "@/lib/permissions";

export function useIncognito() {
  const { t } = useTranslation();
  const { data: session, refresh } = authClient.useSession();
  const [pending, setPending] = useState(false);

  const enabled = session?.user.incognito ?? false;
  const available =
    enabled ||
    hasManagementPermission(
      session?.user.permissions ?? 0,
      ManagementPermission.INCOGNITO,
    );

  const toggle = async () => {
    setPending(true);
    const response = await setIncognito({ body: { enabled: !enabled } });
    if (response.error) {
      setPending(false);
      toast.error(
        apiErrorMessage(response.error, t("common:state.genericError")),
      );
      return;
    }
    await refresh();
    setPending(false);
    toast.success(
      enabled
        ? t("activity:incognito.disabled")
        : t("activity:incognito.enabled"),
    );
  };

  return { enabled, available, pending, toggle };
}

export function IncognitoMenuItem() {
  const { t } = useTranslation();
  const { enabled, available, pending, toggle } = useIncognito();

  if (!available) return null;

  return (
    <DropdownMenuItem
      closeOnClick={false}
      disabled={pending}
      onClick={() => void toggle()}
      className="cursor-pointer"
    >
      <VenetianMask className="size-4" />
      <span className="flex-1 text-sm">{t("activity:incognito.menuItem")}</span>
      <Switch checked={enabled} tabIndex={-1} className="pointer-events-none" />
    </DropdownMenuItem>
  );
}

export function IncognitoFrame() {
  const { t } = useTranslation();
  const { enabled, pending, toggle } = useIncognito();

  if (!enabled) return null;

  return (
    <>
      <div
        aria-hidden
        className="pointer-events-none fixed inset-0 z-100 border-4 border-violet-500"
      />
      <div className="fixed top-0 left-1/2 z-100 -translate-x-1/2">
        <div className="flex items-center gap-2 rounded-b-lg bg-violet-500 py-1 pr-1 pl-3 text-xs font-medium text-white shadow-md">
          <VenetianMask className="size-4" />
          <span>{t("activity:incognito.banner")}</span>
          <button
            type="button"
            disabled={pending}
            onClick={() => void toggle()}
            aria-label={t("activity:incognito.turnOff")}
            title={t("activity:incognito.turnOff")}
            className="rounded p-0.5 hover:bg-white/20 disabled:opacity-50"
          >
            <X className="size-3.5" />
          </button>
        </div>
      </div>
    </>
  );
}
