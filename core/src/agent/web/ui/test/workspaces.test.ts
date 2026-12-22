import { describe, expect, test } from "bun:test";
import { readWorkspaceView } from "../src/lib/workspaces";

const workspace = "11111111-1111-4111-8111-111111111111";
const other = "22222222-2222-4222-8222-222222222222";
const timestamp = "2026-01-01T00:00:00Z";
function view() {
  return { schema: 1, workspace: { id: workspace, name: "Research", description: "", context: "Small shared context",
    state: "active", revision: "9007199254740993", access_revision: "1", cleanup_pending: false, created_at: timestamp, updated_at: timestamp },
    notes: [], tags: [], activity_ids: [] };
}
describe("Workspace shared wire", () => {
  test("preserves exact displayed revisions and optional old fields", () => {
    expect(readWorkspaceView(view()).workspace.revision).toBe("9007199254740993");
    expect(readWorkspaceView(view()).workspace.read_links).toEqual([]);
    expect(readWorkspaceView(view()).workspace.access_revision).toBe("1");
  });
  test("rejects authority fields, mixed owners/domains and unsafe lifecycle claims", () => {
    expect(() => readWorkspaceView({ ...view(), owner_uid: 1000 })).toThrow();
    expect(() => readWorkspaceView({ ...view(), workspace: { ...view().workspace, cleanup_pending: true } })).toThrow();
    expect(() => readWorkspaceView({ ...view(), tags: [{ id: other, workspace_id: other, path: "/home/user/file.txt", kind: "file", created_at: timestamp }] })).toThrow();
  });
});
