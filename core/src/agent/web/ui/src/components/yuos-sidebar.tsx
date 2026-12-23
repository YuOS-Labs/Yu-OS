/**
 * yu's primary navigation rail. Same structure as open-agents'
 * `inbox-sidebar.tsx`: SidebarHeader (brand + "New chat") +
 * SidebarContent (nav group, Workspaces with their chats, then the chats
 * without a Workspace grouped by date) + SidebarFooter (status pill). The visual language is verbatim — we
 * keep the same shadcn Sidebar primitive and class names; only the
 * concepts being displayed are remapped to yu (no repos / branches /
 * GitHub OAuth — instead chat / tasks / approvals / inbox / settings).
 */

import {
  Activity,
  Brain,
  Archive,
  ArchiveRestore,
  ChevronDown,
  Folder,
  GitFork,
  Inbox,
  MessageSquare,
  MoreHorizontal,
  Moon,
  Pencil,
  Plus,
  Search,
  ShieldCheck,
  Settings,
  Sun,
  Target,
  ShoppingBag,
  Package,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";

import { api } from "@/lib/api";
import { received, t } from "@/lib/i18n";
import { useNotifications } from "@/lib/notifications";
import { isActive, navigate, useRoute } from "@/lib/router";
import {
  fetchSessions,
  parseTs,
  sessionsChanged,
  sessionTime,
  sessionTitle,
  useSpaces,
  type Session,
} from "@/lib/spaces";
import { setTheme, useTheme, type Theme } from "@/lib/theme";
import { cn } from "@/lib/utils";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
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
} from "@/components/ui/sidebar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

const NAV_ITEMS: Array<{
  key: string;
  label: string;
  icon: typeof MessageSquare;
  href: string;
}> = [
  { key: "apps", label: t("Apps"), icon: Package, href: "/apps" },
  { key: "app-store", label: t("Yu OS Store"), icon: ShoppingBag, href: "/app-store" },
  { key: "activities", label: t("Activities"), icon: Target, href: "/activities" },
  { key: "approvals", label: t("Approvals"), icon: ShieldCheck, href: "/approvals" },
  { key: "memory", label: t("Memory"), icon: Brain, href: "/memory" },
  { key: "nearby", label: t("Nearby Sharing"), icon: Archive, href: "/nearby" },
  { key: "inbox", label: t("Inbox"), icon: Inbox, href: "/inbox" },
  { key: "events", label: t("System Events"), icon: Activity, href: "/events" },
  { key: "settings", label: t("Settings"), icon: Settings, href: "/settings" },
];

export function YuSidebar({ meta }: { meta: any }) {
  const current = useRoute();
  const { unreadCount } = useNotifications();
  const spaces = useSpaces();
  const [archived, setArchived] = useState<Session[]>([]);
  const [navOpen, setNavOpen] = useState(true);
  const [spacesOpen, setSpacesOpen] = useState(true);
  const [toggledSpaces, setToggledSpaces] = useState<Record<string, boolean>>({});
  const [chatsOpen, setChatsOpen] = useState(true);
  const [searchOpen, setSearchOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [showArchived, setShowArchived] = useState(false);
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [busySession, setBusySession] = useState<string | null>(null);
  const [renameSession, setRenameSession] = useState<Session | null>(null);
  const [renameTitle, setRenameTitle] = useState("");

  useEffect(() => {
    if (!showArchived) return;
    let cancelled = false;
    const refresh = () =>
      void fetchSessions(true).then(
        (list) => !cancelled && setArchived(list.sessions),
        (error) => !cancelled && setSessionError(error?.message || t("Failed to load conversations")),
      );
    refresh();
    window.addEventListener("yuos:sessions-changed", refresh);
    return () => {
      cancelled = true;
      window.removeEventListener("yuos:sessions-changed", refresh);
    };
  }, [showArchived]);

  const workspaces = spaces.workspaces ?? [];
  const query = search.trim().toLowerCase();
  const { chatsIn, grouped } = useMemo(() => {
    const known = new Set((spaces.workspaces ?? []).map((workspace) => workspace.id));
    const chatsIn = new Map<string, Session[]>();
    const loose: Session[] = [];
    for (const session of byRecency(spaces.sessions)) {
      if (session.workspace_id && known.has(session.workspace_id)) {
        chatsIn.set(session.workspace_id, [...(chatsIn.get(session.workspace_id) ?? []), session]);
      } else {
        loose.push(session);
      }
    }
    let listed = loose;
    if (showArchived || query) {
      listed = byRecency(showArchived ? archived : spaces.sessions).filter((session) =>
        `${sessionTitle(session)} ${session.id}`.toLowerCase().includes(query),
      );
    }
    return { chatsIn, grouped: groupByDate(listed) };
  }, [spaces.workspaces, spaces.sessions, archived, showArchived, query]);
  const activeSpace = current.startsWith("/workspaces/")
    ? current.slice("/workspaces/".length)
    : spaces.sessions.find((session) => current === `/chat/${session.id}`)?.workspace_id;

  async function updateSession(
    session: Session,
    changes: { title?: string; archived?: boolean },
  ) {
    setBusySession(session.id);
    setSessionError(null);
    try {
      await api.post(`/api/sessions/${encodeURIComponent(session.id)}`, changes);
      sessionsChanged();
      return true;
    } catch (error: any) {
      setSessionError(error?.message || t("Failed to update conversation"));
      return false;
    } finally {
      setBusySession(null);
    }
  }

  async function forkSession(session: Session) {
    setBusySession(session.id);
    setSessionError(null);
    try {
      const response = await api.post<{ session: Session }>(
        `/api/sessions/${encodeURIComponent(session.id)}/fork`,
      );
      setShowArchived(false);
      sessionsChanged();
      navigate(`/chat/${response.session.id}`);
    } catch (error: any) {
      setSessionError(error?.message || t("Failed to fork conversation"));
    } finally {
      setBusySession(null);
    }
  }

  async function saveRename() {
    if (!renameSession) return;
    const title = renameTitle.trim();
    if (!title) return;
    if (await updateSession(renameSession, { title })) setRenameSession(null);
  }

  const chatRow = (session: Session) => (
    <SidebarMenuItem key={session.id} className="group/session flex items-center">
      <SidebarMenuButton
        isActive={current === `/chat/${session.id}`}
        onClick={() => navigate(`/chat/${session.id}`)}
        className="h-auto min-w-0 flex-1 py-1.5"
        tooltip={sessionTitle(session)}
      >
        <span className="min-w-0 flex-1 truncate text-xs">{sessionTitle(session)}</span>
        {session.legacy && (
          <span
            className="text-[9px] uppercase tracking-wide text-muted-foreground"
            title={t("Previous conversation (read-only)")}
          >
            {t("read only")}
          </span>
        )}
      </SidebarMenuButton>
      {session.manageable !== false && (
        <RowMenu label={t("Manage conversation: {title}", { title: sessionTitle(session) })} group="session">
          <DropdownMenuItem
            onSelect={() => {
              setRenameSession(session);
              setRenameTitle(session.title || "");
            }}
          >
            <Pencil className="mr-2 h-3.5 w-3.5" />
            {t("Rename")}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => void forkSession(session)}>
            <GitFork className="mr-2 h-3.5 w-3.5" />
            {t("Fork conversation")}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={() => void updateSession(session, { archived: !session.archived })}>
            {session.archived ? (
              <ArchiveRestore className="mr-2 h-3.5 w-3.5" />
            ) : (
              <Archive className="mr-2 h-3.5 w-3.5" />
            )}
            {session.archived ? t("Restore to active") : t("Archive")}
          </DropdownMenuItem>
        </RowMenu>
      )}
    </SidebarMenuItem>
  );

  return (
    <Sidebar collapsible="offcanvas" className="border-r">
      <SidebarHeader className="gap-2">
        <div className="flex items-center justify-between px-2 py-1.5">
          <div className="flex items-center gap-2">
            <Logo />
            <div className="grid leading-tight">
              <span className="text-sm font-semibold tracking-tight">Yu OS</span>
              <span className="text-[11px] text-muted-foreground">
                {meta?.hostname || "localhost"}
              </span>
            </div>
          </div>
          <ThemeToggle />
        </div>
        <Button
          variant="default"
          size="sm"
          className="mx-2 h-8 justify-start gap-2 text-xs font-medium"
          onClick={() => navigate("/")}
        >
          <Plus className="h-3.5 w-3.5" />
          {t("New chat")}
        </Button>
      </SidebarHeader>

      <SidebarContent>
        <SidebarGroup>
          <button
            type="button"
            onClick={() => setNavOpen((v) => !v)}
            className="flex w-full items-center gap-1.5 px-2 text-xs text-sidebar-foreground/70 hover:text-sidebar-foreground"
          >
            <ChevronDown
              className={cn("h-3.5 w-3.5 transition-transform", navOpen ? "" : "-rotate-90")}
            />
            <SidebarGroupLabel className="px-0">{t("Navigation")}</SidebarGroupLabel>
          </button>
          {navOpen && (
            <SidebarGroupContent>
              <SidebarMenu>
                {NAV_ITEMS.map((item) => {
                  const active = isActive(item.href, current);
                  const Icon = item.icon;
                  return (
                    <SidebarMenuItem key={item.key}>
                      <SidebarMenuButton
                        isActive={active}
                        onClick={() => navigate(item.href)}
                        tooltip={item.label}
                      >
                        <Icon className="h-4 w-4" />
                        <span>{item.label}</span>
                        {item.key === "inbox" && unreadCount > 0 && (
                          <span className="ml-auto min-w-5 rounded-full bg-destructive px-1 text-center text-[10px] leading-5 text-destructive-foreground">
                            {unreadCount > 99 ? "99+" : unreadCount}
                          </span>
                        )}
                      </SidebarMenuButton>
                    </SidebarMenuItem>
                  );
                })}
              </SidebarMenu>
            </SidebarGroupContent>
          )}
        </SidebarGroup>

        <SidebarGroup>
          <SectionHeader
            label={t("Workspaces")}
            open={spacesOpen}
            onToggle={() => setSpacesOpen((open) => !open)}
            action={t("New workspace")}
            icon={Plus}
            onAction={() =>
              spaces.open({ kind: "create", onCreated: (id) => navigate(`/workspaces/${id}`) })
            }
          />
          {spacesOpen && (
            <SidebarGroupContent>
              <SidebarMenu>
                {workspaces.map((workspace) => {
                  const chats = chatsIn.get(workspace.id) ?? [];
                  const open = toggledSpaces[workspace.id] ?? activeSpace === workspace.id;
                  return (
                    <li key={workspace.id}>
                      <div className="group/space flex items-center">
                        <button
                          type="button"
                          aria-label={t(open ? "Collapse {name}" : "Expand {name}", { name: workspace.name })}
                          aria-expanded={open}
                          className="rounded p-1 text-muted-foreground hover:bg-sidebar-accent"
                          onClick={() => setToggledSpaces((toggled) => ({ ...toggled, [workspace.id]: !open }))}
                        >
                          <ChevronDown
                            className={cn("h-3.5 w-3.5 transition-transform", open ? "" : "-rotate-90")}
                          />
                        </button>
                        <SidebarMenuButton
                          isActive={current === `/workspaces/${workspace.id}`}
                          onClick={() => {
                            setToggledSpaces((toggled) => ({ ...toggled, [workspace.id]: true }));
                            navigate(`/workspaces/${workspace.id}`);
                          }}
                          className="min-w-0 flex-1 pl-1.5"
                        >
                          <Folder className="h-4 w-4" />
                          <span>{workspace.name}</span>
                        </SidebarMenuButton>
                        <RowMenu label={t("Manage workspace: {name}", { name: workspace.name })} group="space">
                          <DropdownMenuItem onSelect={() => spaces.open({ kind: "rename", workspace })}>
                            <Pencil className="mr-2 h-3.5 w-3.5" />
                            {t("Rename")}
                          </DropdownMenuItem>
                          <DropdownMenuItem onSelect={() => spaces.open({ kind: "delete", workspace })}>
                            <Trash2 className="mr-2 h-3.5 w-3.5" />
                            {t("Delete")}
                          </DropdownMenuItem>
                        </RowMenu>
                      </div>
                      {open && chats.length > 0 && (
                        <SidebarMenu className="ml-2.5 w-auto border-l pl-3">{chats.map(chatRow)}</SidebarMenu>
                      )}
                    </li>
                  );
                })}
              </SidebarMenu>
            </SidebarGroupContent>
          )}
        </SidebarGroup>

        <SidebarGroup>
          <SectionHeader
            label={t("Chats")}
            open={chatsOpen}
            onToggle={() => setChatsOpen((open) => !open)}
            action={searchOpen ? t("Close search") : t("Search conversations")}
            icon={searchOpen ? X : Search}
            onAction={() => {
              setSearchOpen(!searchOpen);
              setChatsOpen(true);
              setSearch("");
            }}
          />
          {chatsOpen && (
            <SidebarGroupContent>
              {searchOpen && (
                <Input
                  aria-label={t("Search conversations")}
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder={t("Search conversations")}
                  className="mx-2 mb-2 h-8 w-auto text-xs"
                  autoFocus
                />
              )}
              {(sessionError || spaces.error) && (
                <p role="alert" className="px-2 pb-2 text-xs text-destructive">
                  {sessionError || spaces.error}
                </p>
              )}
              {grouped.length === 0 && (query || showArchived) && (
                <p className="px-2 py-2 text-[11px] text-muted-foreground">
                  {query ? t("No matching conversations.") : t("No archived conversations.")}
                </p>
              )}
              {grouped.map(([label, list]) => (
                <div key={label} className="mb-2">
                  <div className="px-2 pb-1 pt-2 text-[10px] font-medium uppercase tracking-wider text-muted-foreground/70">
                    {label}
                  </div>
                  <SidebarMenu>{list.map(chatRow)}</SidebarMenu>
                </div>
              ))}
              {spaces.truncated && !showArchived && (
                <p className="px-2 pb-2 text-[11px] text-muted-foreground">
                  {t("Showing the newest 1,000 conversations.")}
                </p>
              )}
              <Button
                variant="ghost"
                size="sm"
                className="h-7 w-full justify-start gap-2 px-2 text-xs text-muted-foreground"
                onClick={() => {
                  setShowArchived((value) => !value);
                  setSearch("");
                }}
              >
                {showArchived ? (
                  <ArchiveRestore className="h-3.5 w-3.5" />
                ) : (
                  <Archive className="h-3.5 w-3.5" />
                )}
                {showArchived ? t("Active conversations") : t("Archived conversations")}
              </Button>
            </SidebarGroupContent>
          )}
        </SidebarGroup>
      </SidebarContent>

      <SidebarFooter>
        <SidebarFooterUser meta={meta} />
      </SidebarFooter>
      <Dialog
        open={renameSession !== null}
        onOpenChange={(open) => {
          if (!open && busySession === null) setRenameSession(null);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("Rename conversation")}</DialogTitle>
            <DialogDescription>
              {t("This changes presentation metadata only. Conversation history and task identity stay unchanged.")}
            </DialogDescription>
          </DialogHeader>
          <label className="grid gap-2 text-sm">
            <span>{t("Conversation title")}</span>
            <Input
              aria-label={t("Conversation title")}
              value={renameTitle}
              onChange={(event) => setRenameTitle(event.target.value)}
              maxLength={128}
              autoFocus
            />
          </label>
          <DialogFooter>
            <Button
              variant="outline"
              onClick={() => setRenameSession(null)}
              disabled={busySession !== null}
            >
              {t("Cancel")}
            </Button>
            <Button
              onClick={() => void saveRename()}
              disabled={!renameTitle.trim() || busySession !== null}
            >
              {t("Save")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Sidebar>
  );
}

function SectionHeader({
  label,
  open,
  onToggle,
  action,
  icon: Icon,
  onAction,
}: {
  label: string;
  open: boolean;
  onToggle: () => void;
  action: string;
  icon: typeof Plus;
  onAction: () => void;
}) {
  return (
    <div className="flex items-center pr-1">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex flex-1 items-center gap-1.5 px-2 text-xs text-sidebar-foreground/70 hover:text-sidebar-foreground"
      >
        <ChevronDown className={cn("h-3.5 w-3.5 transition-transform", open ? "" : "-rotate-90")} />
        <SidebarGroupLabel className="px-0">{label}</SidebarGroupLabel>
      </button>
      <button
        type="button"
        aria-label={action}
        title={action}
        onClick={onAction}
        className="rounded p-1 text-muted-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground"
      >
        <Icon className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

function RowMenu({
  label,
  group,
  children,
}: {
  label: string;
  group: "session" | "space";
  children: ReactNode;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={label}
          className={cn(
            "mr-1 rounded p-1 text-muted-foreground opacity-0 hover:bg-sidebar-accent hover:text-sidebar-accent-foreground focus:opacity-100",
            group === "session" ? "group-hover/session:opacity-100" : "group-hover/space:opacity-100",
          )}
        >
          <MoreHorizontal className="h-3.5 w-3.5" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent side="right" align="start">
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function Logo() {
  // Provide an inverted variant for dark mode so the strokes stay visible.
  return (
    <span className="relative grid h-7 w-7 place-items-center">
      <img
        src="/yuos-symbol.svg"
        alt=""
        className="h-6 w-6 object-contain dark:hidden"
      />
      <img
        src="/yuos-symbol-dark.svg"
        alt=""
        className="hidden h-6 w-6 object-contain dark:block"
      />
    </span>
  );
}

function ThemeToggle() {
  const theme = useTheme();
  // Collapse "system" to whichever colour scheme it is currently
  // resolving to. A single click then unambiguously flips the visible
  // theme — no hidden tri-state surprises.
  const effective: "dark" | "light" =
    theme === "system"
      ? (typeof window !== "undefined" &&
        window.matchMedia("(prefers-color-scheme: dark)").matches
          ? "dark"
          : "light")
      : theme;
  const next: Theme = effective === "dark" ? "light" : "dark";
  const Icon = effective === "dark" ? Sun : Moon;
  const label = effective === "dark" ? t("Switch to light mode") : t("Switch to dark mode");
  // Deliberately a plain Button — no Radix Tooltip / DropdownMenu
  // wrapping. The previous implementation nested a Tooltip around a
  // DropdownMenuTrigger via two layers of `asChild`, and Tooltip's
  // pointer-event handlers ate the click so the menu never opened.
  // A direct `onClick` toggle is simpler, more discoverable, and
  // cannot suffer the same bug.
  return (
    <Button
      variant="ghost"
      size="icon"
      className="h-7 w-7"
      aria-label={label}
      title={label}
      onClick={() => setTheme(next)}
    >
      <Icon className="h-3.5 w-3.5" />
    </Button>
  );
}

function SidebarFooterUser({ meta }: { meta: any }) {
  const provider = meta?.provider || "unconfigured";
  const model = meta?.model || "";
  const ready = provider && provider !== "mock" && provider !== "unconfigured";
  return (
    <DropdownMenu>
      <Tooltip>
        <TooltipTrigger asChild>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className="mx-1 my-1 flex items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-sidebar-accent hover:text-sidebar-accent-foreground focus:outline-none"
            >
              <Avatar className="h-7 w-7">
                <AvatarFallback className="bg-sidebar-primary text-sidebar-primary-foreground text-xs">
                  {(meta?.hostname || "C").slice(0, 1).toUpperCase()}
                </AvatarFallback>
              </Avatar>
              <div className="grid flex-1 leading-tight">
                <span className="truncate text-xs font-medium">
                  {meta?.hostname || t("local")}
                </span>
                <span className="flex items-center gap-1 text-[10px] text-muted-foreground">
                  <span
                    className={cn(
                      "h-1.5 w-1.5 rounded-full",
                      ready ? "bg-emerald-500" : "bg-yellow-500",
                    )}
                  />
                  <span className="truncate">
                    {received(provider)}
                    {model ? ` · ${model}` : ""}
                  </span>
                </span>
              </div>
            </button>
          </DropdownMenuTrigger>
        </TooltipTrigger>
        <TooltipContent side="right">{t("Settings & sign-out")}</TooltipContent>
      </Tooltip>
      <DropdownMenuContent side="right" align="end" className="w-56">
        <DropdownMenuLabel className="text-xs text-muted-foreground">
          {received(provider)}
          {meta?.model ? ` · ${meta.model}` : ""}
        </DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={() => navigate("/settings")}>
          <Settings className="mr-2 h-3.5 w-3.5" />
          {t("Settings")}
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => navigate("/settings/about")}>
          {t("About")}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem
          className="text-destructive focus:text-destructive"
          onClick={() => {
            try {
              localStorage.removeItem("yuos.token");
            } catch {}
            location.reload();
          }}
        >
          {t("Sign out")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function byRecency(sessions: Session[]): Session[] {
  return sessions.slice().sort((left, right) => sessionTime(right) - sessionTime(left));
}

function groupByDate(sessions: Session[]): Array<[string, Session[]]> {
  const now = new Date();
  const today = startOfDay(now);
  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  const sevenDaysAgo = new Date(today);
  sevenDaysAgo.setDate(sevenDaysAgo.getDate() - 7);

  const buckets: Record<"today" | "yesterday" | "week" | "older", Session[]> = {
    today: [],
    yesterday: [],
    week: [],
    older: [],
  };

  for (const s of sessions) {
    const ts = parseTs(s.updated_at ?? s.created_at);
    const d = ts ? new Date(ts) : null;
    if (!d) {
      buckets.older.push(s);
    } else if (d >= today) {
      buckets.today.push(s);
    } else if (d >= yesterday) {
      buckets.yesterday.push(s);
    } else if (d >= sevenDaysAgo) {
      buckets.week.push(s);
    } else {
      buckets.older.push(s);
    }
  }

  const groups: Array<[string, Session[]]> = [
    [t("Today"), buckets.today],
    [t("Yesterday"), buckets.yesterday],
    [t("Last 7 days"), buckets.week],
    [t("Older"), buckets.older],
  ];
  return groups.filter(([, list]) => list.length > 0);
}

function startOfDay(d: Date) {
  const c = new Date(d);
  c.setHours(0, 0, 0, 0);
  return c;
}
