"""OS Workspace integration for Yu OS Applications.

Provides two capability tiers:
1. ``offer`` — unprivileged hand-off for any desktop App (Files, Yu Mail,
   Calendar, or third-party GUIs) to pre-fill the owner's Workspace sharing
   confirmation sheet with paths and/or canonical ``ObjectRef``s.
2. Observation, reverse-lookup, and management calls (``list_workspaces``,
   ``get``, ``for_path``, ``for_object``, ``create``, ``update``, ``archive``,
   ``share_path``, ``unshare_path``, ``share_object``, ``unshare_object``)
   over ``system.workspace.control`` for official Apps holding
   ``workspace.observe`` / ``workspace.manage``.
"""

from __future__ import annotations

import json
import os
import select
import socket
import struct
import subprocess
import threading
import time
import unicodedata
from typing import Any, Sequence

from .app import _resolve_yu_binary
from .generated import ObjectRef
from .gui import ASK_YU_LAUNCHER, ASK_YU_PROTOCOL, ASK_YU_REQUEST_LIMIT, _read_exact, _validate_launcher
from .kernel import KernelDenied, KernelUnavailable, call_json_with_stdin_binary
from .objects import format_reference

MAX_OFFER_ITEMS = 16

__all__ = [
    "MAX_OFFER_ITEMS",
    "archive",
    "create",
    "encode_offer",
    "for_object",
    "for_path",
    "get",
    "list_workspaces",
    "offer",
    "share",
    "share_object",
    "share_path",
    "unshare",
    "unshare_object",
    "unshare_path",
    "update",
]


def _validate_path(path: str) -> None:
    if (
        not isinstance(path, str)
        or not path
        or len(path.encode("utf-8")) > 4096
        or not path.startswith("/")
        or path == "/"
        or any(unicodedata.category(ch) == "Cc" for ch in path)
        or any(part in (".", "..") for part in path.split("/"))
    ):
        raise ValueError("Workspace path must be a normalized absolute Linux path")


def _path_covers(tag: dict[str, Any], candidate: str) -> bool:
    root = str(tag.get("path") or "")
    if tag.get("kind") == "directory":
        prefix = root.rstrip("/") + "/"
        return candidate == root or candidate.startswith(prefix)
    return candidate == root


def encode_offer(
    *,
    paths: Sequence[str] = (),
    objects: Sequence[ObjectRef] = (),
    app_id: str | None = None,
) -> dict[str, Any]:
    """Validate and build the ``workspace_share`` Ask Yu OS launcher payload."""
    resolved_app = (app_id if app_id is not None else os.environ.get("YUOS_APP_ID", "")).strip()
    if not resolved_app:
        raise ValueError("offer requires YUOS_APP_ID or an explicit app_id")
    total = len(paths) + len(objects)
    if total == 0 or total > MAX_OFFER_ITEMS:
        raise ValueError(f"Workspace offer requires 1..={MAX_OFFER_ITEMS} items (got {total})")
    checked_paths: list[str] = []
    for p in paths:
        _validate_path(p)
        if p not in checked_paths:
            checked_paths.append(p)
    checked_objects: list[str] = []
    for obj in objects:
        uri = format_reference(obj)
        if uri not in checked_objects:
            checked_objects.append(uri)
    request: dict[str, Any] = {
        "protocol": ASK_YU_PROTOCOL,
        "app": resolved_app,
        "intent": "workspace_share",
    }
    if checked_paths:
        request["paths"] = checked_paths
    if checked_objects:
        request["objects"] = checked_objects
    return request


def offer(
    *,
    paths: Sequence[str] = (),
    objects: Sequence[ObjectRef] = (),
    app_id: str | None = None,
) -> None:
    """Open the OS Workspace sharing confirmation sheet with pre-filled items."""
    request = encode_offer(paths=paths, objects=objects, app_id=app_id)
    payload = json.dumps(request, separators=(",", ":")).encode("utf-8")
    if len(payload) > ASK_YU_REQUEST_LIMIT:
        raise ValueError("Workspace offer exceeds the Ask Yu OS protocol limit")
    _validate_launcher()
    child = subprocess.Popen(
        [ASK_YU_LAUNCHER, "--protocol", str(ASK_YU_PROTOCOL)],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    try:
        assert child.stdout is not None
        announced, _, _ = select.select([child.stdout], [], [], 5)
        announcement = child.stdout.readline(257) if announced else b""
        prefix = f"SOCKET {ASK_YU_PROTOCOL} @".encode()
        if (
            len(announcement) > 256
            or not announcement.startswith(prefix)
            or not announcement.endswith(b"\n")
        ):
            raise RuntimeError("invalid Ask Yu OS socket announcement")
        endpoint = announcement[len(prefix) : -1]
        if not endpoint:
            raise RuntimeError("empty Ask Yu OS socket endpoint")
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as channel:
            channel.settimeout(5)
            channel.connect(b"\0" + endpoint)
            if _read_exact(channel, 8) != b"READY 1\n":
                raise RuntimeError("unexpected Ask Yu OS launcher handshake")
            channel.sendall(struct.pack(">I", len(payload)) + payload)
            channel.shutdown(socket.SHUT_WR)
            if _read_exact(channel, 11) != b"ACCEPTED 1\n":
                raise RuntimeError("unexpected Ask Yu OS acceptance response")
    except Exception:
        child.kill()
        child.wait()
        raise
    threading.Thread(target=child.wait, name="ask-yu-offer-reaper", daemon=True).start()


def _request(request: dict[str, Any]) -> dict[str, Any]:
    encoded = json.dumps(request, ensure_ascii=False).encode("utf-8")
    if len(encoded) > 256 * 1024:
        raise ValueError("Workspace request exceeds 256 KiB")
    deadline = time.time_ns() // 1_000_000 + 10_000
    try:
        return call_json_with_stdin_binary(
            _resolve_yu_binary(),
            ["__workspace", "--request-stdin"],
            encoded,
            deadline_unix_ms=deadline,
        )
    except (KernelDenied, KernelUnavailable) as error:
        raise ValueError(str(error)) from error


def _change(change: dict[str, Any]) -> dict[str, Any]:
    return _request({"operation": "change", "change": change})


def list_workspaces() -> list[dict[str, Any]]:
    """Every non-deleted Workspace of the owner (``workspace.observe``)."""
    return _request({"operation": "list"})["workspaces"]


def get(id: str) -> dict[str, Any]:
    """One Workspace with its shared paths (``tags``), ``objects``, and ``notes``."""
    return _request({"operation": "get", "id": id})


def for_path(path: str) -> list[dict[str, Any]]:
    """Return all active Workspaces whose shared paths cover ``path``."""
    _validate_path(path)
    matched: list[dict[str, Any]] = []
    for ws in list_workspaces():
        if ws.get("state") != "active":
            continue
        view = get(ws["id"])
        if any(_path_covers(tag, path) for tag in view.get("tags", [])):
            matched.append(view["workspace"])
    return matched


def for_object(obj: ObjectRef) -> list[dict[str, Any]]:
    """Return all active Workspaces containing the canonical ``ObjectRef``."""
    target_uri = format_reference(obj)
    matched: list[dict[str, Any]] = []
    for ws in list_workspaces():
        if ws.get("state") != "active":
            continue
        view = get(ws["id"])
        for member in view.get("objects", []):
            try:
                if format_reference(member["object"]) == target_uri:
                    matched.append(view["workspace"])
                    break
            except Exception:
                continue
    return matched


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


def share_path(id: str, path: str) -> dict[str, Any]:
    """Share an absolute file or folder path read-only with the Workspace."""
    _validate_path(path)
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "tag",
        "id": id,
        "expected_revision": revision,
        "path": path,
    })


def unshare_path(id: str, share_id: str) -> dict[str, Any]:
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "untag",
        "id": id,
        "expected_revision": revision,
        "tag_id": share_id,
    })


# Backwards-compatible aliases
share = share_path
unshare = unshare_path


def share_object(id: str, obj: ObjectRef) -> dict[str, Any]:
    """Share a canonical App ``ObjectRef`` (e.g. email or calendar event) with a Workspace."""
    format_reference(obj)
    clean: dict[str, Any] = {
        "app_id": obj["app_id"],
        "object_type": obj["object_type"],
        "object_id": obj["object_id"],
    }
    if obj.get("revision") is not None:
        clean["revision"] = obj["revision"]
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "attach_object",
        "id": id,
        "expected_revision": revision,
        "object": clean,
    })


def unshare_object(id: str, member_id: str) -> dict[str, Any]:
    revision = get(id)["workspace"]["revision"]
    return _change({
        "action": "detach_object",
        "id": id,
        "expected_revision": revision,
        "member_id": member_id,
    })
