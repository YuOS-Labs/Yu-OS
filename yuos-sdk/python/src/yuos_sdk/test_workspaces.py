"""Tests for the unified Python Workspace SDK."""

from __future__ import annotations

import json
import os
import stat

import pytest

from . import workspaces


def test_encode_offer_validates_paths_and_objects():
    obj = {"app_id": "email", "object_type": "mail-message", "object_id": "msg/1"}
    encoded = workspaces.encode_offer(
        paths=["/home/user/report.pdf"],
        objects=[obj],
        app_id="yuos-mail",
    )
    assert encoded == {
        "protocol": 1,
        "app": "yuos-mail",
        "intent": "workspace_share",
        "paths": ["/home/user/report.pdf"],
        "objects": ["app://email/mail-message?id=msg%2F1"],
    }

    with pytest.raises(ValueError, match="1..=16"):
        workspaces.encode_offer(app_id="yuos-mail")

    with pytest.raises(ValueError, match="normalized absolute"):
        workspaces.encode_offer(paths=["relative/file.txt"], app_id="yuos-files")


def test_workspace_transport_uses_stdin_and_supports_object_lookup(tmp_path, monkeypatch):
    argv_log = tmp_path / "argv.txt"
    stdin_log = tmp_path / "stdin.jsonl"
    fake_yu = tmp_path / "yu"
    fake_yu.write_text(
        f"""#!/usr/bin/env python3
import json, sys
open({str(argv_log)!r}, "a").write(" ".join(sys.argv[1:]) + "\\n")
body = sys.stdin.read()
open({str(stdin_log)!r}, "a").write(body + "\\n")
req = json.loads(body)
if req["operation"] == "list":
    data = {{"workspaces": [{{"id": "w1", "name": "Launch", "state": "active", "revision": 2,
                              "description": "", "context": "", "created_at": "t", "updated_at": "t"}}]}}
elif req["operation"] == "get":
    data = {{
        "schema": 1,
        "workspace": {{"id": "w1", "name": "Launch", "state": "active", "revision": 2,
                       "description": "", "context": "", "created_at": "t", "updated_at": "t"}},
        "tags": [{{"id": "t1", "workspace_id": "w1", "path": "/home/u/docs", "kind": "directory", "created_at": "t"}}],
        "objects": [{{"id": "m1", "workspace_id": "w1",
                      "object": {{"app_id": "calendar", "object_type": "local-event", "object_id": "ev-9"}},
                      "created_at": "t"}}],
        "notes": [], "activity_ids": [],
    }}
else:
    data = {{"schema": 1, "workspace": {{"id": "w1", "name": "Launch", "state": "active", "revision": 3,
             "description": "", "context": "", "created_at": "t", "updated_at": "t"}},
             "tags": [], "objects": [], "notes": [], "activity_ids": []}}
print(json.dumps({{"ok": True, "wire_version": 1, "data": data}}))
""",
        encoding="utf-8",
    )
    fake_yu.chmod(stat.S_IRWXU)
    monkeypatch.setenv("YUOS_KERNEL_BIN", str(fake_yu))

    by_path = workspaces.for_path("/home/u/docs/spec.md")
    assert [w["id"] for w in by_path] == ["w1"]

    by_obj = workspaces.for_object({"app_id": "calendar", "object_type": "local-event", "object_id": "ev-9"})
    assert [w["id"] for w in by_obj] == ["w1"]

    workspaces.share_object("w1", {"app_id": "email", "object_type": "mail-message", "object_id": "m-2"})
    last_req = json.loads(stdin_log.read_text().strip().splitlines()[-1])
    assert last_req == {
        "operation": "change",
        "change": {
            "action": "attach_object",
            "id": "w1",
            "expected_revision": 2,
            "object": {"app_id": "email", "object_type": "mail-message", "object_id": "m-2"},
        },
    }
    for line in argv_log.read_text().splitlines():
        assert "__workspace --request-stdin" in line
        assert "m-2" not in line