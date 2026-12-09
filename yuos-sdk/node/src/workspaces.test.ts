import { test } from "node:test";
import assert from "node:assert/strict";

import { encodeOffer, pathCovers, type ResourceTag } from "./workspaces";

test("encodeOffer validates paths, objects, and bounds", () => {
  const payload = encodeOffer({
    appId: "yuos-mail",
    paths: ["/home/u/brief.md"],
    objects: [{ app_id: "email", object_type: "mail-message", object_id: "msg/7" }],
  });
  assert.deepEqual(payload, {
    protocol: 1,
    app: "yuos-mail",
    intent: "workspace_share",
    paths: ["/home/u/brief.md"],
    objects: ["app://email/mail-message?id=msg%2F7"],
  });

  assert.throws(() => encodeOffer({ appId: "yuos-mail" }), /1\.\.=16/);
  assert.throws(
    () => encodeOffer({ appId: "yuos-files", paths: ["relative/path.txt"] }),
    /normalized absolute/,
  );
});

test("pathCovers matches exact files and directory descendants only", () => {
  const dirTag: ResourceTag = {
    id: "t1",
    workspace_id: "w1",
    path: "/home/u/project",
    kind: "directory",
    created_at: "2026-01-01T00:00:00Z",
  };
  assert.equal(pathCovers(dirTag, "/home/u/project/plan.md"), true);
  assert.equal(pathCovers(dirTag, "/home/u/project-2/plan.md"), false);
});
