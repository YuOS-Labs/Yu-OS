"""Path-safety helpers shared by the apps."""

from __future__ import annotations

import os
from typing import Optional


class PathOutsideScope(Exception):
    """Raised when a realpath escapes the declared scope root."""


def safe_realpath(path: str, scope_root: Optional[str] = None) -> str:
    """Return ``os.path.realpath(path)``; optionally enforce that the
    result lies inside ``scope_root``.
    """
    if not isinstance(path, str):
        raise TypeError(f"path must be a string, got {type(path).__name__}")
    resolved = os.path.realpath(path)
    if scope_root is None:
        return resolved
    root = os.path.realpath(scope_root)
    try:
        common = os.path.commonpath([root, resolved])
    except ValueError as exc:
        raise PathOutsideScope(
            f"path {path!r} (realpath {resolved!r}) is outside scope {root!r}"
        ) from exc
    if common != root:
        raise PathOutsideScope(
            f"path {path!r} (realpath {resolved!r}) is outside scope {root!r}"
        )
    return resolved
