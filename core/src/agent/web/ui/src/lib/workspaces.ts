import { api } from "@/lib/api";
import { record } from "@/lib/api-shapes";
import { readAppView } from "@/lib/apps";
import { t } from "@/lib/i18n";

export type WorkspaceState = "active" | "archived" | "deleted";
export type Draft = { name: string; description: string; context: string };
export type SelectedSource = { tag_id: string; path: string };
export type ReadTarget = { kind: "job" | "conversation"; id: string };
export type ReadLink = { id: string; source_workspace_id: string; target: ReadTarget; note_ids: string[];
  sources: SelectedSource[]; expires_at: string; created_at: string };
export type Workspace = Draft & { id: string; state: WorkspaceState; revision: string; cleanup_pending: boolean;
  access_revision: string;
  read_links: ReadLink[]; created_at: string; updated_at: string };
export type Note = { id: string; workspace_id: string; title: string; content: string; source: "owner_note" | "agent_report";
  source_job_id: string | null; revision: string; created_at: string; updated_at: string };
export type Tag = { id: string; workspace_id: string; path: string; kind: "file" | "directory"; created_at: string };
export type ObjectRef = { app_id: string; object_type: string; object_id: string; revision?: string };
export type WorkspaceObject = { id: string; workspace_id: string; object: ObjectRef; created_at: string };
export type WorkspaceView = { schema: 1; workspace: Workspace; notes: Note[]; tags: Tag[]; objects: WorkspaceObject[]; activity_ids: string[] };
export type WorkspaceAction =
  | { action: "create"; draft: Draft }
  | { action: "update"; id: string; expected_revision: string; draft: Draft }
  | { action: "archive"; id: string; expected_revision: string; archived: boolean }
  | { action: "delete"; id: string; expected_revision: string; confirm: true }
  | { action: "tag"; id: string; expected_revision: string; path: string }
  | { action: "untag"; id: string; expected_revision: string; tag_id: string }
  | { action: "attach_object"; id: string; expected_revision: string; object: ObjectRef }
  | { action: "detach_object"; id: string; expected_revision: string; member_id: string }
  | { action: "put_note"; id: string; expected_revision: string; note_id?: string; note: { title: string; content: string } }
  | { action: "forget_note"; id: string; expected_revision: string; note_id: string }
  | { action: "bind_activity" | "unbind_activity"; id: string; expected_revision: string; activity_id: string }
  | { action: "read_link"; id: string; expected_revision: string; source_workspace_id: string; target: ReadTarget;
      note_ids: string[]; sources: SelectedSource[]; expires_at: string }
  | { action: "revoke_link"; id: string; expected_revision: string; link_id: string };

function invalid(): never { throw new Error(t("Invalid Workspace response. Refresh before changing context or sharing.")); }
function obj(value: unknown, required: string[], optional: string[] = []): Record<string, unknown> {
  if (!record(value) || !required.every((key) => Object.prototype.hasOwnProperty.call(value, key))
    || Object.keys(value).some((key) => !required.includes(key) && !optional.includes(key))) invalid();
  return value;
}
function text(value: unknown, max = 8192, empty = true): string {
  if (typeof value !== "string" || !empty && !value.trim() || new TextEncoder().encode(value).length > max
    || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(value)) invalid();
  return value;
}
export function workspaceId(value: unknown): string {
  const id = text(value, 36, false);
  if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id)) invalid();
  return id;
}
function revision(value: unknown): string {
  if (typeof value !== "string" || !/^[1-9][0-9]{0,18}$/.test(value) || BigInt(value) > 9223372036854775807n) invalid();
  return value;
}
function time(value: unknown): string { const result = text(value, 64, false); if (!Number.isFinite(Date.parse(result))) invalid(); return result; }
function bool(value: unknown): boolean { if (typeof value !== "boolean") invalid(); return value; }
function choice<const T extends readonly string[]>(value: unknown, choices: T): T[number] {
  const selected = choices.find((choice) => choice === value); if (selected === undefined) invalid(); return selected;
}
function list<T>(value: unknown, max: number, read: (value: unknown) => T): T[] {
  if (!Array.isArray(value) || value.length > max) invalid(); return value.map(read);
}
function unique<T extends { id: string }>(values: T[]): T[] {
  if (new Set(values.map((value) => value.id)).size !== values.length) invalid(); return values;
}
function path(value: unknown): string {
  const result = text(value, 4096, false);
  if (!result.startsWith("/") || result === "/" || result.split("/").some((part) => part === "." || part === "..")) invalid();
  return result;
}
function readLink(value: unknown): ReadLink {
  const row = obj(value, ["id", "source_workspace_id", "target", "note_ids", "sources", "expires_at", "created_at"]);
  const target = obj(row.target, ["kind", "id"]);
  const kind = choice(target.kind, ["job", "conversation"] as const);
  const note_ids = list(row.note_ids, 16, workspaceId);
  const sources = list(row.sources, 16, (value) => { const source = obj(value, ["tag_id", "path"]);
    return { tag_id: workspaceId(source.tag_id), path: path(source.path) }; });
  if (!note_ids.length && !sources.length || note_ids.length + sources.length > 16
    || new Set(note_ids).size !== note_ids.length || new Set(sources.map((source) => source.path)).size !== sources.length) invalid();
  const targetId = text(target.id, 128, false);
  if (kind === "job") workspaceId(targetId);
  else if (!/^ses_[A-Za-z0-9_-]+$/.test(targetId)) invalid();
  return { id: workspaceId(row.id), source_workspace_id: workspaceId(row.source_workspace_id),
    target: { kind, id: targetId }, note_ids, sources, expires_at: time(row.expires_at), created_at: time(row.created_at) };
}
function readWorkspace(value: unknown): Workspace {
  const row = obj(value, ["id", "name", "description", "context", "state", "revision", "cleanup_pending", "created_at", "updated_at"], ["read_links", "access_revision"]);
  const result: Workspace = { id: workspaceId(row.id), name: text(row.name, 240, false),
    description: text(row.description), context: text(row.context), state: choice(row.state, ["active", "archived", "deleted"] as const),
    revision: revision(row.revision), access_revision: row.access_revision === undefined ? "1" : revision(row.access_revision), cleanup_pending: bool(row.cleanup_pending), created_at: time(row.created_at),
    updated_at: time(row.updated_at), read_links: row.read_links === undefined ? [] : unique(list(row.read_links, 16, readLink)) };
  if (result.cleanup_pending && result.state !== "deleted" || result.read_links.some((link) => link.source_workspace_id === result.id)) invalid();
  return result;
}
function readNote(value: unknown): Note {
  const row = obj(value, ["id", "workspace_id", "title", "content", "source", "source_job_id", "revision", "created_at", "updated_at"]);
  const result: Note = { id: workspaceId(row.id), workspace_id: workspaceId(row.workspace_id), title: text(row.title, 240, false),
    content: text(row.content), source: choice(row.source, ["owner_note", "agent_report"] as const),
    source_job_id: row.source_job_id === null ? null : workspaceId(row.source_job_id), revision: revision(row.revision),
    created_at: time(row.created_at), updated_at: time(row.updated_at) };
  if ((result.source === "owner_note") !== (result.source_job_id === null)) invalid();
  return result;
}
function readTag(value: unknown): Tag {
  const row = obj(value, ["id", "workspace_id", "path", "kind", "created_at"]);
  return { id: workspaceId(row.id), workspace_id: workspaceId(row.workspace_id), path: path(row.path),
    kind: choice(row.kind, ["file", "directory"] as const), created_at: time(row.created_at) };
}
function readWorkspaceObject(value: unknown): WorkspaceObject {
  const row = obj(value, ["id", "workspace_id", "object", "created_at"]);
  const ref = obj(row.object, ["app_id", "object_type", "object_id"], ["revision"]);
  const app_id = text(ref.app_id, 128, false);
  const object_type = text(ref.object_type, 64, false);
  if (!/^[a-z][a-z0-9_-]*$/.test(app_id) || !/^[a-z][a-z0-9_-]*$/.test(object_type)) invalid();
  const object_id = text(ref.object_id, 1024, false);
  const rev = ref.revision === undefined ? undefined : text(ref.revision, 128, false);
  return { id: workspaceId(row.id), workspace_id: workspaceId(row.workspace_id),
    object: rev === undefined ? { app_id, object_type, object_id } : { app_id, object_type, object_id, revision: rev },
    created_at: time(row.created_at) };
}
export function readWorkspaceView(value: unknown): WorkspaceView {
  if (new TextEncoder().encode(JSON.stringify(value)).length > 2 * 1024 * 1024) invalid();
  const row = obj(value, ["schema", "workspace", "notes", "tags", "activity_ids"], ["objects"]);
  if (row.schema !== 1) invalid();
  const objects = row.objects === undefined ? [] : unique(list(row.objects, 128, readWorkspaceObject));
  const result: WorkspaceView = { schema: 1, workspace: readWorkspace(row.workspace),
    notes: unique(list(row.notes, 64, readNote)), tags: unique(list(row.tags, 128, readTag)),
    objects, activity_ids: list(row.activity_ids, 1000, workspaceId) };
  if (result.notes.some((note) => note.workspace_id !== result.workspace.id)
    || result.tags.some((tag) => tag.workspace_id !== result.workspace.id)
    || result.objects.some((member) => member.workspace_id !== result.workspace.id)
    || new Set(result.activity_ids).size !== result.activity_ids.length) invalid();
  return result;
}
export function readWorkspaceList(value: unknown): Workspace[] {
  const row = obj(value, ["schema", "workspaces"]); if (row.schema !== 1) invalid();
  return unique(list(row.workspaces, 64, readWorkspace));
}

export const NOTES_APP = "yuos-notes";

/** Titles of the owner's notes by id, from the Notes App; a Workspace itself only holds their ids. */
export async function noteTitles(): Promise<Map<string, string>> {
  const view = readAppView(await api.post<unknown>(`/api/apps/${NOTES_APP}/open`), NOTES_APP);
  try {
    const { result } = await api.post<{ result: { structuredContent?: { notes?: unknown } } }>(
      `/api/apps/${NOTES_APP}/call`,
      { view_id: view.view_id, tool: `${NOTES_APP}.list`, arguments: {} },
    );
    const notes = result.structuredContent?.notes;
    if (!Array.isArray(notes)) invalid();
    return new Map(notes.map(({ id, title }) => [text(id, 128, false), text(title, 1024)]));
  } finally {
    void api.post(`/api/app-views/${view.view_id}/close`).catch(() => {});
  }
}

export const workspaceApi = {
  list: async (signal?: AbortSignal) => readWorkspaceList(await api.get<unknown>("/api/workspaces", { signal })),
  get: async (id: string, signal?: AbortSignal) => {
    const view = readWorkspaceView(await api.get<unknown>(`/api/workspaces/${workspaceId(id)}`, { signal }));
    if (view.workspace.id !== id) invalid(); return view;
  },
  control: async (action: WorkspaceAction) => {
    const view = readWorkspaceView(await api.post<unknown>("/api/workspaces/control", { request: action }));
    if ("id" in action && (view.workspace.id !== action.id || BigInt(view.workspace.revision) <= BigInt(action.expected_revision))) invalid();
    if (action.action === "create" && view.workspace.revision !== "1") invalid();
    return view;
  },
  conversation: async (workspace: string) => {
    const response = obj(await api.post<unknown>("/api/sessions", { workspace_id: workspaceId(workspace) }), ["session"]);
    if (!record(response.session) || typeof response.session.id !== "string" || !/^ses_[A-Za-z0-9_-]+$/.test(response.session.id)
      || response.session.workspace_id !== workspace) invalid();
    return response.session.id;
  },
};

export type LearnedFact = { line: number; text: string; date: string };
/** Facts Yu learned in a Workspace, one per line of its memory note. */
export function learnedNote(id: string) { return { kind: "note", name: `WORKSPACE-${id}.md` } as const; }
export function learnedFacts(note: string): LearnedFact[] {
  return note.split("\n").flatMap((raw, line) => {
    const entry = raw.trim();
    if (!entry || entry.startsWith("#")) return [];
    const [text, metadata = ""] = entry.replace(/^- /, "").replace(/^\[[^\]]*\] /, "").split(" _(");
    return [{ line, text, date: metadata.match(/^(?:observed_at=)?(\d[\d-]{9})/)?.[1] ?? "" }];
  });
}
