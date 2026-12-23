/**
 * Top-level shell. SidebarProvider + yu sidebar + main inset that
 * route-switches between pages. Same layout pattern as
 * `open-agents/apps/web/app/inbox-shell.tsx`.
 */

import { Bell } from "lucide-react";
import { useEffect, useState } from "react";

import { TokenGate } from "@/components/token-gate";
import { YuSidebar } from "@/components/yuos-sidebar";
import { SidebarInset, SidebarProvider, SidebarTrigger } from "@/components/ui/sidebar";
import { Separator } from "@/components/ui/separator";
import { TooltipProvider } from "@/components/ui/tooltip";
import { t } from "@/lib/i18n";
import { NotificationProvider, useNotifications } from "@/lib/notifications";
import { navigate, useRoute } from "@/lib/router";
import { sessionTitle, SpacesProvider, useSpaces } from "@/lib/spaces";

import { ChatPage } from "@/pages/chat";
import { ActivitiesPage } from "@/pages/activities";
import { TasksPage } from "@/pages/tasks";
import { ApprovalsPage } from "@/pages/approvals";
import { EventsPage } from "@/pages/inbox";
import { NotificationsPage } from "@/pages/notifications";
import { SystemPage } from "@/pages/system";
import { SettingsPage } from "@/pages/settings";
import { MemoryPage } from "@/pages/memory";
import { NearbyPage } from "@/pages/nearby";
import { AppStorePage } from "@/pages/app-store";
import { AppsPage } from "@/pages/apps";
import { AppPage } from "@/pages/app";

export default function App() {
  const [meta, setMeta] = useState<any>(null);

  return (
    <TooltipProvider delayDuration={250}>
      <TokenGate onMeta={setMeta}>
        <NotificationProvider>
          <SpacesProvider>
            <SidebarProvider>
              <YuSidebar meta={meta} />
              <SidebarInset>
                <Header />
                <main className="flex-1 overflow-hidden">
                  <Router meta={meta} />
                </main>
              </SidebarInset>
            </SidebarProvider>
          </SpacesProvider>
        </NotificationProvider>
      </TokenGate>
    </TooltipProvider>
  );
}

function Header() {
  const route = useRoute();
  const { unreadCount } = useNotifications();
  const { workspaces, sessions } = useSpaces();
  const chat = sessions.find((session) => route === `/chat/${session.id}`);
  const workspace = workspaces?.find((candidate) => candidate.id === chat?.workspace_id);
  return (
    <header className="flex h-12 shrink-0 items-center gap-2 border-b px-3">
      <SidebarTrigger />
      <Separator orientation="vertical" className="mx-1 h-5" />
      {workspace && (
        <>
          <button
            type="button"
            className="max-w-48 truncate text-sm text-muted-foreground hover:text-foreground"
            onClick={() => navigate(`/workspaces/${workspace.id}`)}
          >
            {workspace.name}
          </button>
          <span className="text-sm text-muted-foreground">/</span>
        </>
      )}
      <h1 className="min-w-0 truncate text-sm font-medium">{chat ? sessionTitle(chat) : routeTitle(route)}</h1>
      <button
        type="button"
        className="relative ml-auto rounded-md p-2 hover:bg-muted"
        title={t("Notifications")}
        onClick={() => navigate("/inbox")}
      >
        <Bell className="h-4 w-4" />
        {unreadCount > 0 && (
          <span className="absolute -right-0.5 -top-0.5 min-w-4 rounded-full bg-destructive px-1 text-center text-[10px] leading-4 text-destructive-foreground">
            {unreadCount > 99 ? "99+" : unreadCount}
          </span>
        )}
      </button>
    </header>
  );
}

function routeTitle(route: string): string {
  if (route.startsWith("/app-store")) return t("Yu OS Store");
  if (route.startsWith("/apps")) return t("Apps");
  if (route.startsWith("/workspaces/")) return "";
  if (route.startsWith("/nearby")) return t("Nearby Sharing");
  if (route.startsWith("/activities")) return t("Activities");
  if (route.startsWith("/tasks")) return t("Tasks");
  if (route.startsWith("/approvals")) return t("Approvals");
  if (route.startsWith("/inbox")) return t("Inbox");
  if (route.startsWith("/notifications")) return t("Inbox");
  if (route.startsWith("/events")) return t("System Events");
  if (route.startsWith("/system")) return t("System");
  if (route.startsWith("/settings")) return t("Settings");
  if (route.startsWith("/memory")) return t("Memory");
  return t("Chat");
}

function Router({ meta }: { meta: any }) {
  const route = useRoute();
  if (route.startsWith("/app-store")) return <AppStorePage />;
  if (route.startsWith("/apps/")) return <AppPage />;
  if (route === "/apps") return <AppsPage />;
  if (route.startsWith("/nearby")) return <NearbyPage />;
  if (route.startsWith("/activities")) return <ActivitiesPage />;
  if (route.startsWith("/tasks")) return <TasksPage />;
  if (route.startsWith("/approvals")) return <ApprovalsPage />;
  if (route.startsWith("/inbox")) return <NotificationsPage />;
  if (route.startsWith("/notifications")) return <NotificationsPage />;
  if (route.startsWith("/events")) return <EventsPage />;
  if (route.startsWith("/system")) return <SystemPage />;
  if (route.startsWith("/settings")) return <SettingsPage meta={meta} />;
  if (route.startsWith("/memory")) return <MemoryPage />;
  return <ChatPage meta={meta} />;
}
