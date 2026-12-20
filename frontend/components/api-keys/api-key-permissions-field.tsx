import { useTranslation } from "react-i18next";
import { PermissionsField } from "@/components/permissions-field";
import { FieldDescription } from "@/components/ui/field";
import type { Grant } from "@/lib/permissions";

export function ApiKeyPermissionsField({
  scoped,
  value,
  onChange,
  grantable,
}: {
  scoped: boolean;
  value: Grant;
  onChange: (value: Grant) => void;
  grantable: Grant;
}) {
  const { t } = useTranslation();

  if (scoped) {
    return (
      <PermissionsField
        value={value}
        onChange={onChange}
        grantable={grantable}
      />
    );
  }

  return (
    <>
      <FieldDescription>
        {t("project:apiKeys.permissionsField.serverDescription")}
      </FieldDescription>
      <PermissionsField
        scopes={["admin", "project", "server", "database"]}
        value={value}
        onChange={onChange}
        grantable={grantable}
      />
    </>
  );
}
