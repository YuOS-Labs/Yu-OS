/**
 * OS Workspace integration for Yu OS Node Applications.
 *
 * Provides unprivileged `offer` hand-offs for any desktop App plus
 * capability-gated observation, reverse-lookup, and management calls
 * (`workspace.observe` / `workspace.manage`) for official Apps.
 */
import { type ObjectRef, stringifyWireJson } from "./generated";
import { sendAskYuRequest } from "./gui";
import { format_reference } from "./objects";
import { yuCallJson } from "./transport";

export const MAX_OFFER_ITEMS = 16;
const CONTROL = /\p{Cc}/u;

export type WorkspaceState = "active" | "archived" | "deleted";
export type ResourceKind = "file" | "directory";
export type NoteSource = "owner_note" | "agent_report";

export interface Workspace {
  id: string;
  name: string;
  description: string;
  context: string;
  state: WorkspaceState;
  revision: number;
  access_revision?: number;
  cleanup_pending?: boolean;
  created_at: string;
  updated_at: string;
}

export interface ResourceTag {
  id: string;
  workspace_id: string;
  path: string;
  kind: ResourceKind;
  created_at: string;
}

export interface WorkspaceObject {
  id: string;
  workspace_id: string;
  object: ObjectRef;
  created_at: string;
}

export interface WorkspaceNote {
  id: string;
  workspace_id: string;
  title: string;
  content: string;
  source: NoteSource;
  source_job_id: string | null;
  revision: number;
  created_at: string;
  updated_at: string;
}

export interface WorkspaceView {
  schema: number;
  workspace: Workspace;
  notes: WorkspaceNote[];
  tags: ResourceTag[];
  objects: WorkspaceObject[];
  activity_ids: string[];
}

export interface OfferOptions {
  paths?: string[];
  objects?: ObjectRef[];
  appId?: string;
}

function validatePath(path: string): void {
  if (
    typeof path !== "string" ||
    !path ||
    Buffer.byteLength(path, "utf8") > 4096 ||
    !path.startsWith("/") ||
    path === "/" ||
    CONTROL.test(path) ||
    path.split("/").some((part) => part === "." || part === "..")
  ) {
    throw new Error("Workspace path must be a normalized absolute Linux path");
  }
}

export function pathCovers(tag: ResourceTag, candidate: string): boolean {
  if (tag.kind === "directory") {
    const prefix = tag.path.replace(/\/+$/, "") + "/";
    return candidate === tag.path || candidate.startsWith(prefix);
  }
  return candidate === tag.path;
}

export function encodeOffer(options: OfferOptions): Record<string, unknown> {
  const resolvedApp = (options.appId ?? process.env.YUOS_APP_ID ?? "").trim();
  if (!resolvedApp) {
    throw new Error("offer requires YUOS_APP_ID or an explicit appId");
  }
  const paths = options.paths ?? [];
  const objects = options.objects ?? [];
  const total = paths.length + objects.length;
  if (total === 0 || total > MAX_OFFER_ITEMS) {
    throw new Error(`Workspace offer requires 1..=${MAX_OFFER_ITEMS} items (got ${total})`);
  }
  const checkedPaths: string[] = [];
  for (const p of paths) {
    validatePath(p);
    if (!checkedPaths.includes(p)) checkedPaths.push(p);
  }
  const checkedObjects: string[] = [];
  for (const obj of objects) {
    const uri = format_reference(obj);
    if (!checkedObjects.includes(uri)) checkedObjects.push(uri);
  }
  const request: Record<string, unknown> = {
    protocol: 1,
    app: resolvedApp,
    intent: "workspace_share",
  };
  if (checkedPaths.length) request.paths = checkedPaths;
  if (checkedObjects.length) request.objects = checkedObjects;
  return request;
}

export async function offer(options: OfferOptions): Promise<void> {
  await sendAskYuRequest(encodeOffer(options));
}

function callWorkspace<T>(payload: Record<string, unknown>): T {
  const input = stringifyWireJson(payload as never);
  if (Buffer.byteLength(input, "utf8") > 256 * 1024) {
    throw new Error("Workspace request exceeds 256 KiB");
  }
  return yuCallJson("workspace", ["__workspace", "--request-stdin"], 10_000, input) as T;
}

function changeWorkspace(change: Record<string, unknown>): WorkspaceView {
  return callWorkspace<WorkspaceView>({ operation: "change", change });
}

export function listWorkspaces(): Workspace[] {
  const res = callWorkspace<{ workspaces: Workspace[] }>({ operation: "list" });
  return res.workspaces ?? [];
}

export function get(id: string): WorkspaceView {
  return callWorkspace<WorkspaceView>({ operation: "get", id });
}

export function forPath(path: string): Workspace[] {
  validatePath(path);
  const matched: Workspace[] = [];
  for (const ws of listWorkspaces()) {
    if (ws.state !== "active") continue;
    const view = get(ws.id);
    if ((view.tags ?? []).some((tag) => pathCovers(tag, path))) {
      matched.push(view.workspace);
    }
  }
  return matched;
}

export function forObject(obj: ObjectRef): Workspace[] {
  const targetUri = format_reference(obj);
  const matched: Workspace[] = [];
  for (const ws of listWorkspaces()) {
    if (ws.state !== "active") continue;
    const view = get(ws.id);
    const found = (view.objects ?? []).some((member) => {
      try {
        return format_reference(member.object) === targetUri;
      } catch {
        return false;
      }
    });
    if (found) matched.push(view.workspace);
  }
  return matched;
}

export function create(
  name: string,
  description = "",
  context = "",
): WorkspaceView {
  return changeWorkspace({
    action: "create",
    draft: { name, description, context },
  });
}

export function update(
  id: string,
  patch: { name?: string; description?: string; context?: string },
): WorkspaceView {
  const current = get(id).workspace;
  return changeWorkspace({
    action: "update",
    id,
    expected_revision: current.revision,
    draft: {
      name: patch.name ?? current.name,
      description: patch.description ?? current.description,
      context: patch.context ?? current.context,
    },
  });
}

export function archive(id: string, archived = true): WorkspaceView {
  const revision = get(id).workspace.revision;
  return changeWorkspace({
    action: "archive",
    id,
    expected_revision: revision,
    archived,
  });
}

export function sharePath(id: string, path: string): WorkspaceView {
  validatePath(path);
  const revision = get(id).workspace.revision;
  return changeWorkspace({
    action: "tag",
    id,
    expected_revision: revision,
    path,
  });
}

export function unsharePath(id: string, shareId: string): WorkspaceView {
  const revision = get(id).workspace.revision;
  return changeWorkspace({
    action: "untag",
    id,
    expected_revision: revision,
    tag_id: shareId,
  });
}

export function shareObject(id: string, obj: ObjectRef): WorkspaceView {
  format_reference(obj);
  const clean: Record<string, string> = {
    app_id: obj.app_id,
    object_type: obj.object_type,
    object_id: obj.object_id,
  };
  if (obj.revision !== undefined) clean.revision = obj.revision;
  const revision = get(id).workspace.revision;
  return changeWorkspace({
    action: "attach_object",
    id,
    expected_revision: revision,
    object: clean,
  });
}

export function unshareObject(id: string, memberId: string): WorkspaceView {
  const revision = get(id).workspace.revision;
  return changeWorkspace({
    action: "detach_object",
    id,
    expected_revision: revision,
    member_id: memberId,
  });
}
