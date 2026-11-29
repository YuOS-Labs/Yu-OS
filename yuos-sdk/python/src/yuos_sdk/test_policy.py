"""Strict wire transport tests for ``yuos_sdk.policy``."""

from __future__ import annotations

import json
import os
import subprocess
import unittest
from unittest import mock

from yuos_sdk import policy


def _wire_success(data: dict) -> str:
    return json.dumps({"ok": True, "wire_version": 1, "data": data})


class PolicyTransportTests(unittest.TestCase):
    def test_check_uses_wire_v1_and_returns_decision(self) -> None:
        completed = subprocess.CompletedProcess(
            ["yu"],
            0,
            _wire_success({"decision": "allow", "verb": "fs.read"}),
            "",
        )
        with mock.patch.dict(
            os.environ, {"YUOS_KERNEL_BIN": "/usr/bin/yu"}
        ), mock.patch("subprocess.run", return_value=completed) as run:
            decision = policy.check("fs.read", path="/tmp/file")

        self.assertEqual(decision["decision"], "allow")
        self.assertEqual(
            run.call_args.args[0][:4],
            ["/usr/bin/yu", "--wire=1", "__policy", "check"],
        )

    def test_require_raises_for_a_denied_decision(self) -> None:
        denial = {
            "decision": "deny",
            "verb": "fs.read",
            "summary": "not granted",
        }
        completed = subprocess.CompletedProcess(
            ["yu"], 0, _wire_success(denial), ""
        )
        with mock.patch.dict(
            os.environ, {"YUOS_KERNEL_BIN": "/usr/bin/yu"}
        ), mock.patch("subprocess.run", return_value=completed):
            with self.assertRaises(policy.PermissionDenied) as raised:
                policy.require("fs.read", path="/tmp/file")
        self.assertEqual(raised.exception.denial, denial)

    def test_stderr_json_is_not_a_wire_response(self) -> None:
        completed = subprocess.CompletedProcess(
            ["yu"],
            1,
            "",
            json.dumps(
                {
                    "ok": False,
                    "wire_version": 1,
                    "error": "denied",
                    "code": "PERMISSION_DENIED",
                }
            ),
        )
        with mock.patch.dict(
            os.environ, {"YUOS_KERNEL_BIN": "/usr/bin/yu"}
        ), mock.patch("subprocess.run", return_value=completed):
            with self.assertRaises(policy.PolicyUnavailable):
                policy.check("fs.read", path="/tmp/file")

    def test_repeated_allow_checks_are_cached_only_within_active_mcp_call(self) -> None:
        from yuos_sdk import mcp

        completed = subprocess.CompletedProcess(
            ["yu"],
            0,
            _wire_success({"decision": "allow", "verb": "fs.read"}),
            "",
        )
        with mock.patch.dict(
            os.environ,
            {"YUOS_KERNEL_BIN": "/usr/bin/yu", "YUOS_SESSION": "sess-1"},
        ), mock.patch("subprocess.run", return_value=completed) as run:
            policy.require("fs.read", path="/tmp/file")
            policy.require("fs.read", path="/tmp/file")
            self.assertEqual(run.call_count, 2)

            ctx1 = mcp.CallContext(
                call_id="call-1",
                trace_id="trace-1",
                caller=mcp.McpPrincipal(kind="system-agent", id="agent", owner_uid=1000),
            )
            token = mcp._CURRENT_CONTEXT.set(ctx1)
            try:
                policy.require("fs.read", path="/tmp/file")
                policy.require("fs.read", path="/tmp/file")
                self.assertEqual(run.call_count, 3)
            finally:
                policy.clear_cache()
                mcp._CURRENT_CONTEXT.reset(token)

            token = mcp._CURRENT_CONTEXT.set(ctx1)
            try:
                policy.require("fs.read", path="/tmp/file")
                self.assertEqual(run.call_count, 4)
            finally:
                policy.clear_cache()
                mcp._CURRENT_CONTEXT.reset(token)

    def test_mcp_tool_call_clears_policy_cache_so_next_call_observes_revocation(
        self,
    ) -> None:
        import tempfile
        from pathlib import Path
        from yuos_sdk import mcp

        manifest = {
            "id": "fs",
            "version": "0.1.0",
            "schema_version": 2,
            "name": {"en": "Files"},
            "summary": {"en": "Files service"},
            "runtime": "python",
            "mcp": {
                "entry": "server.py",
                "transport": "stdio",
                "lifecycle": "lazy",
                "tools": [
                    {
                        "name": "fs.plan_write",
                        "summary": {"en": "Plan write"},
                        "args": [{"name": "path", "kind": "path", "required": True}],
                        "needs": [{"verb": "data.db.write", "scope": {"kind": "literal", "value": "fs-change-plans"}}],
                    }
                ],
            },
        }
        denied_verb: list[Optional[str]] = [None]

        def fake_run(cmd: list[str], **_: object) -> subprocess.CompletedProcess[str]:
            verb = cmd[4]
            decision = "deny" if verb == denied_verb[0] else "allow"
            return subprocess.CompletedProcess(
                cmd, 0, _wire_success({"decision": decision, "verb": verb}), ""
            )

        with tempfile.TemporaryDirectory() as tmp:
            manifest_path = Path(tmp) / "app.json"
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            app = mcp.App.from_manifest(manifest_path)

            @app.tool("fs.plan_write")
            def handle_plan_write(path: str) -> dict[str, object]:
                policy.require("fs.read", path=path)
                policy.require("fs.read", path=path)
                policy.require("data.db.write", name="fs-change-plans")
                return {"ok": True}

            params = {
                "name": "fs.plan_write",
                "arguments": {"path": "/tmp/agenda.txt"},
                "_meta": {
                    "yuos.dev/call-context": {
                        "wire_version": 1,
                        "call_id": "test-call",
                        "trace_id": "test-trace",
                        "session_id": "synthetic-fs",
                        "task_id": "test-task",
                        "caller": {
                            "kind": "system-agent",
                            "id": "test-agent-session",
                            "owner_uid": 1000,
                        },
                    }
                },
            }
            with mock.patch.dict(
                os.environ,
                {"YUOS_KERNEL_BIN": "/usr/bin/yu", "YUOS_SESSION": "synthetic-fs"},
            ), mock.patch("subprocess.run", side_effect=fake_run) as run:
                first = app._handle_request("tools/call", params, True)
                self.assertFalse(first.get("isError"))
                # Two identical fs.read checks + one data.db.write check = 2 subprocess calls
                self.assertEqual(run.call_count, 2)

                denied_verb[0] = "data.db.write"
                second = app._handle_request("tools/call", params, True)
                self.assertTrue(second.get("isError"))
                self.assertEqual(run.call_count, 4)


if __name__ == "__main__":
    unittest.main()
