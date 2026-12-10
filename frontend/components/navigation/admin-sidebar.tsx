import Link from "@/components/link";
import {
  Boxes,
  Database,
  LayoutDashboard,
  ShieldCheck,
  FolderKanban,
  Globe,
  History,
  Home,
  KeyRound,
  Layers,
  Network,
  Rocket,
  Server,
  Users,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { AppLogo, hasLogo } from "@/components/brand/app-logo";
import { SidebarCommand } from "@/components/sidebar/sidebar-command";
import { appConfig } from "@/constants/config";
import { NavUserMenu } from "./nav-user-menu";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarRail,
} from "@/components/ui/sidebar";
import {
  hasManagementPermission,
  ManagementPermission,
} from "@/lib/permissions";
import { usePathname } from "@/lib/navigation";

export function AdminSidebar({ permissions }: { permissions: number }) {
  const pathname = usePathname();
  const { t } = useTranslation();

  const adminGroups = [
    {
      label: t("navigation:adminSidebar.groups.access"),
      items: [
        {
          title: t("common:nav.users"),
          href: "/admin/users",
          icon: Users,
          permission: ManagementPermission.USER_VIEW,
        },
        {
          title: t("common:nav.apiKeys"),
          href: "/admin/api-keys",
          icon: KeyRound,
          permission: ManagementPermission.API_KEYS_VIEW,
        },
      ],
    },
    {
      label: t("navigation:adminSidebar.groups.workloads"),
      items: [
        {
          title: t("common:nav.projects"),
          href: "/admin/projects",
          icon: FolderKanban,
          permission: 0,
        },
        {
          title: t("common:nav.servers"),
          href: "/admin/servers",
          icon: Server,
          permission: 0,
        },
        {
          title: t("common:nav.templates"),
          href: "/admin/templates",
          icon: Boxes,
          permission: ManagementPermission.SERVER_MANAGE,
        },
        {
          title: t("navigation:adminSidebar.items.deployConfigs"),
          href: "/admin/deploy-configs",
          icon: Rocket,
          permission: ManagementPermission.SERVER_MANAGE,
        },
      ],
    },
    {
      label: t("navigation:adminSidebar.groups.infrastructure"),
      items: [
        {
          title: t("common:nav.nodes"),
          href: "/admin/nodes",
          icon: Network,
          permission: ManagementPermission.NODES_VIEW,
        },
        {
          title: t("navigation:adminSidebar.items.groups"),
          href: "/admin/groups",
          icon: Layers,
          permission: ManagementPermission.NODES_VIEW,
        },
        {
          title: t("navigation:adminSidebar.items.domains"),
          href: "/admin/domains",
          icon: Globe,
          permission: ManagementPermission.DOMAINS_VIEW,
        },
        {
          title: t("common:nav.databases"),
          href: "/admin/databases",
          icon: Database,
          permission: ManagementPermission.DATABASE_HOSTS_VIEW,
        },
      ],
    },
    {
      label: t("navigation:adminSidebar.groups.diagnostics"),
      items: [
        {
          title: t("admin-integrity:title"),
          href: "/admin/integrity",
          icon: ShieldCheck,
          permission: ManagementPermission.INTEGRITY_VIEW,
        },
        {
          title: t("activity:title"),
          href: "/admin/activity",
          icon: History,
          permission: ManagementPermission.ACTIVITY_VIEW,
        },
      ],
    },
  ];

  const visibleGroups = adminGroups
    .map((group) => ({
      label: group.label,
      items: group.items.filter((item) =>
        hasManagementPermission(permissions, item.permission),
      ),
    }))
    .filter((group) => group.items.length > 0);

  return (
    <Sidebar collapsible="icon" variant="inset">
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              size="lg"
              className="h-10"
              render={<Link href="/admin" />}
            >
              {hasLogo ? (
                <AppLogo className="size-7 shrink-0" />
              ) : (
                <ShieldCheck />
              )}
              <div className="grid flex-1 text-left text-sm leading-tight group-data-[collapsible=icon]:hidden">
                <span className="truncate font-semibold">
                  {appConfig.appName}
                </span>
                <span className="truncate text-xs text-muted-foreground">
                  {t("navigation:adminSidebar.subtitle")}
                </span>
              </div>
            </SidebarMenuButton>
          </SidebarMenuItem>
          <SidebarMenuItem>
            <SidebarCommand />
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>

      <SidebarContent>
        <SidebarGroup>
          <SidebarGroupContent>
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton
                  tooltip={t("common:nav.overview")}
                  isActive={pathname === "/admin"}
                  render={<Link href="/admin" />}
                >
                  <LayoutDashboard />
                  <span>{t("common:nav.overview")}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>

        {visibleGroups.map((group) => (
          <SidebarGroup key={group.label}>
            <SidebarGroupLabel>{group.label}</SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {group.items.map((item) => (
                  <SidebarMenuItem key={item.href}>
                    <SidebarMenuButton
                      tooltip={item.title}
                      isActive={
                        pathname === item.href ||
                        pathname.startsWith(`${item.href}/`)
                      }
                      render={<Link href={item.href} />}
                    >
                      <item.icon />
                      <span>{item.title}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        ))}
      </SidebarContent>

      <SidebarFooter>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              tooltip={t("navigation:adminSidebar.backToApp")}
              render={<Link href="/" />}
            >
              <Home />
              <span>{t("navigation:adminSidebar.backToApp")}</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
        <SidebarMenu>
          <SidebarMenuItem>
            <NavUserMenu variant="sidebar" />
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>

      <SidebarRail />
    </Sidebar>
  );
}
