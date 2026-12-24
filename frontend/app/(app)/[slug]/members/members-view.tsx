"use client";

import type { Grant } from "@/lib/permissions";
import { useTranslation } from "react-i18next";

import { InviteMemberDialog } from "./invite-member-dialog";
import { MembersTable } from "./members-table";
import type { ProjectMember } from "@/types/api";

interface MembersViewProps {
  projectId: string;
  ownerId: number;
  members: ProjectMember[];
  /** The permissions the viewer may grant in this project. */
  grantable: Grant;
}

export function MembersView({
  projectId,
  ownerId,
  members,
  grantable,
}: MembersViewProps) {
  const { t } = useTranslation();

  return (
    <div className="space-y-6">
      <div className="flex flex-col md:flex-row md:items-center justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold">{t("common:nav.members")}</h1>
          <p className="text-sm text-muted-foreground">
            {t("project:members.description")}
          </p>
        </div>
        <InviteMemberDialog projectId={projectId} grantable={grantable} />
      </div>
      <div className="space-y-8">
        <MembersTable
          members={members}
          projectId={projectId}
          ownerId={ownerId}
          grantable={grantable}
        />
      </div>
    </div>
  );
}
