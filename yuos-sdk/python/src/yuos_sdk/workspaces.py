"""The owner's Workspaces through the OS (`system.workspace.control`).

Official Apps only. Each change is made against the revision just read, so a
Workspace that changed underneath (for example by the Agent) is refused rather
than overwritten. Deleting, notes and Activity membership are owner-only and
not offered here.
"""

from __future__ import annotations

import json
import time
from typing import Any

from .app import _resolve_yu_binary
from .kernel import KernelDenied, KernelUnavailable, call_json_with_stdin_binary

__all__ = [
    "archive",
    "create",
    "get",
    "list_workspaces",
    "share",
    "unshare",
    "update",
]


def _request(request: dict[str, Any]) -> dict[str, Any]:
    deadline = time.time_ns() // 1_000_000 + 10_000
    try:
        return call_json_with_stdin_binary(
            _resolve_yu_binary(),
            ["__workspace", json.dumps(request)],
            b"",
            deadline_unix_ms=deadline,
        )
    except (KernelDenied, KernelUnavailable) as error:
        raise ValueError(str(error)) from error


def _change(change: dict[str, Any]) -> dict[str, Any]:
    return _request({"operation": "change", "change": change})


def list_workspaces() -> list[dict[str, Any]]:
    """Every Workspace of the owner, each with its state and revision."""
    return _request({"operation": "list"})["workspaces"]


def get(id: str) -> dict[str, Any]:
    """One Workspace with its shared paths (`tags`) and notes."""
    return _request({"operation": "get", "id": id})


def create(name: str, description: str = "", context: str = "") -> dict[str, Any]:
    return _change({
        "action": "create",
        "draft": {"name": name, "description": description, "context": context},
    })


def update(
    id: str,
    *,
    name: str | None = None,
    description: str | None = None,
    context: str | None = None,
) -> dict[str, Any]:
    """Change only the given fields of the Workspace definition."""
    current = get(id)["workspace"]
    return _change({
        "action": "update",
        "id": id,
        "expected_revision": current["revision"],
        "draft": {
            "name": current["name"] if name is None else name,
            "description": current["description"] if description is None else description,
            "context": current["context"] if context is None else context,
        },
    })


def archive(id: str, archived: bool = True) -> dict[str, Any]:
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "archive",
        "id": id,
        "expected_revision": revision,
        "archived": archived,
    })


def share(id: str, path: str) -> dict[str, Any]:
    """Share an absolute file or folder path read-only with the Workspace."""
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "tag",
        "id": id,
        "expected_revision": revision,
        "path": path,
    })


def unshare(id: str, share_id: str) -> dict[str, Any]:
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "untag",
        "id": id,
        "expected_revision": revision,
        "tag_id": share_id,
    })
