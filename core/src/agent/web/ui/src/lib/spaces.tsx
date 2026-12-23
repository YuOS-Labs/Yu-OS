/**
 * Workspaces and conversations shared by the sidebar, header, composer and
 * Workspace page, with the create, rename and delete dialogs.
 */

import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api } from "@/lib/api";
import { language, t } from "@/lib/i18n";
import { navigate, useRoute } from "@/lib/router";
import { workspaceApi, type Workspace } from "@/lib/workspaces";

export type Session = {
  id: string;
  title?: string | null;
  preview?: string | null;
  updated_at?: number | string;
  created_at?: number | string;
  archived?: boolean;
  manageable?: boolean;
  legacy?: boolean;
  workspace_id?: string | null;
};

export type SessionList = { sessions: Session[]; truncated: boolean };

type SpaceDialog =
  | { kind: "create"; onCreated: (id: string) => void }
  | { kind: "rename" | "delete"; workspace: Workspace };

type Spaces = {
  /** Active Workspaces by name; null until the first load finishes. */
  workspaces: Workspace[] | null;
  sessions: Session[];
  truncated: boolean;
  error: string | null;
  open: (dialog: SpaceDialog) => void;
  save: (workspace: Workspace) => void;
};

const SpacesContext = createContext<Spaces | null>(null);

export function useSpaces(): Spaces {
  const spaces = useContext(SpacesContext);
  if (!spaces) throw new Error("useSpaces requires SpacesProvider");
  return spaces;
}

export async function fetchSessions(archived: boolean): Promise<SessionList> {
  const response = await api.get<Partial<SessionList>>(`/api/sessions${archived ? "?archived=true" : ""}`);
  return { sessions: response.sessions ?? [], truncated: response.truncated === true };
}

export function sessionTitle(session: Session): string {
  return session.title || session.preview || session.id.slice(0, 8);
}

export function parseTs(value: number | string | undefined): number | null {
  if (value == null) return null;
  const seconds = Number(value);
  const ms = Number.isNaN(seconds) ? Date.parse(String(value)) : seconds < 1e12 ? seconds * 1000 : seconds;
  return Number.isNaN(ms) ? null : ms;
}

export const sessionTime = (session: Session) => parseTs(session.updated_at ?? session.created_at) ?? 0;

export function sessionsChanged() {
  window.dispatchEvent(new CustomEvent("yuos:sessions-changed"));
}

function activeByName(workspaces: Workspace[]): Workspace[] {
  return workspaces
    .filter((workspace) => workspace.state === "active")
    .sort((left, right) => left.name.localeCompare(right.name, language));
}

const message = (error: unknown) => (error instanceof Error ? error.message : t("Request failed"));

export function SpacesProvider({ children }: { children: ReactNode }) {
  const [workspaces, setWorkspaces] = useState<Workspace[] | null>(null);
  const [list, setList] = useState<SessionList>({ sessions: [], truncated: false });
  const [error, setError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<SpaceDialog | null>(null);

  useEffect(() => {
    let cancelled = false;
    const load = <T,>(request: () => Promise<T>, apply: (value: T) => void) => () => {
      request().then(
        (value) => {
          if (cancelled) return;
          apply(value);
          setError(null);
        },
        (failure) => {
          if (!cancelled) setError(message(failure));
        },
      );
    };
    const loadSessions = load(() => fetchSessions(false), setList);
    loadSessions();
    load(workspaceApi.list, (all) => setWorkspaces(activeByName(all)))();
    window.addEventListener("yuos:sessions-changed", loadSessions);
    return () => {
      cancelled = true;
      window.removeEventListener("yuos:sessions-changed", loadSessions);
    };
  }, []);

  const save = useCallback(
    (workspace: Workspace) =>
      setWorkspaces((current) =>
        activeByName([...(current ?? []).filter((candidate) => candidate.id !== workspace.id), workspace]),
      ),
    [],
  );
  const spaces = useMemo<Spaces>(
    () => ({ workspaces, ...list, error, open: setDialog, save }),
    [workspaces, list, error, save],
  );
  const close = useCallback(() => setDialog(null), []);

  return (
    <SpacesContext.Provider value={spaces}>
      {children}
      {dialog && <SpaceDialogView dialog={dialog} sessions={list.sessions} close={close} />}
    </SpacesContext.Provider>
  );
}

function SpaceDialogView({
  dialog,
  sessions,
  close,
}: {
  dialog: SpaceDialog;
  sessions: Session[];
  close: () => void;
}) {
  const route = useRoute();
  const { save } = useSpaces();
  const [name, setName] = useState(dialog.kind === "rename" ? dialog.workspace.name : "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (dialog.kind === "create") {
      const created = await workspaceApi.control({
        action: "create",
        draft: { name: name.trim(), description: "", context: "" },
      });
      save(created.workspace);
      dialog.onCreated(created.workspace.id);
      return;
    }
    const { id, revision, description, context } = dialog.workspace;
    if (dialog.kind === "rename") {
      const renamed = await workspaceApi.control({
        action: "update",
        id,
        expected_revision: revision,
        draft: { name: name.trim(), description, context },
      });
      save(renamed.workspace);
      return;
    }
    const chats = sessions.filter((session) => session.workspace_id === id && session.manageable !== false);
    const deleted = await workspaceApi.control({ action: "archive", id, expected_revision: revision, archived: true });
    save(deleted.workspace);
    if (route === `/workspaces/${id}` || chats.some((chat) => route === `/chat/${chat.id}`)) navigate("/");
    try {
      await Promise.all(
        chats.map((chat) => api.post(`/api/sessions/${encodeURIComponent(chat.id)}`, { archived: true })),
      );
    } finally {
      sessionsChanged();
    }
  }

  const ready = !busy && (dialog.kind === "delete" || !!name.trim());
  const title =
    dialog.kind === "create"
      ? t("New workspace")
      : dialog.kind === "rename"
        ? t("Rename workspace")
        : t("Delete {name}?", { name: dialog.workspace.name });

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && close()}>
      <DialogContent className="sm:max-w-md">
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (!ready) return;
            setBusy(true);
            setError(null);
            submit()
              .then(close, (failure) => setError(message(failure)))
              .finally(() => setBusy(false));
          }}
        >
          <DialogHeader>
            <DialogTitle>{title}</DialogTitle>
            <DialogDescription className={dialog.kind === "delete" ? undefined : "sr-only"}>
              {dialog.kind === "delete"
                ? t("Its chats move to the archive and Yu keeps what it learned. Files stay where they are.")
                : t("Workspace name")}
            </DialogDescription>
          </DialogHeader>
          {dialog.kind !== "delete" && (
            <Input
              aria-label={t("Name")}
              placeholder={t("Name")}
              value={name}
              maxLength={80}
              autoFocus
              onChange={(event) => setName(event.target.value)}
            />
          )}
          {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={close}>
              {t("Cancel")}
            </Button>
            <Button type="submit" variant={dialog.kind === "delete" ? "destructive" : "default"} disabled={!ready}>
              {dialog.kind === "create" ? t("Create") : dialog.kind === "rename" ? t("Save") : t("Delete")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
