"""Coarse permission validation for Yu OS App manifests."""

from __future__ import annotations

from typing import Any

VALID_PERMISSIONS: frozenset[str] = frozenset({
    "network",
    "background",
    "usb",
    "printing",
    "files",
    "camera",
    "microphone",
    "location",
    "bluetooth",
    "contacts",
    "calendar",
    "calendar-invitations",
    "calendar-write",
    "screen",
    "notifications",
    "apps",
    "clipboard",
    "ai",
    "browser",
    "full-disk",
    "accessibility",
    "input-monitoring",
})


def validate_permissions(manifest: dict[str, Any]) -> None:
    if not isinstance(manifest, dict):
        raise ValueError("App manifest must be a JSON object")
    if "permissions" not in manifest:
        return
    perms = manifest["permissions"]
    if not isinstance(perms, list):
        raise ValueError("App manifest `permissions` must be an array")
    seen: set[str] = set()
    for entry in perms:
        if not isinstance(entry, str) or entry not in VALID_PERMISSIONS:
            raise ValueError(f"unknown or invalid permission `{entry}`")
        if entry in seen:
            raise ValueError(f"permission `{entry}` is declared twice")
        seen.add(entry)

