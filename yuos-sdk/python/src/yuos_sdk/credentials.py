"""Capability-gated credential loading through the Yu OS runtime CLI."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from typing import Optional, Tuple

from .env_scrub import scrub_env


def load_credential(
    name: str,
    *,
    namespace: str = "default",
    timeout: float = 10,
) -> Tuple[Optional[str], Optional[str]]:
    """Return ``(value, error)`` without exposing secret material in errors."""
    if not isinstance(name, str) or not name.strip():
        return None, "credential name required"
    if not isinstance(namespace, str) or not namespace.strip():
        return None, "credential namespace required"

    yu_bin = (
        os.environ.get("YUOS_BIN")
        or os.environ.get("YUOS_KERNEL_BIN")
        or shutil.which("yu")
    )
    if not yu_bin:
        return None, "yu binary not found"
    try:
        result = subprocess.run(
            [
                yu_bin,
                "credential",
                "load",
                name,
                "--namespace",
                namespace,
            ],
            check=False,
            capture_output=True,
            text=True,
            timeout=timeout,
            env=scrub_env(),
        )
    except FileNotFoundError:
        return None, "yu binary not found"
    except subprocess.TimeoutExpired:
        return None, f"credential load timed out after {timeout}s"
    except OSError as exc:
        return None, f"credential store unavailable: {exc}"

    if result.returncode != 0:
        return None, (
            f"credential load returned {result.returncode} "
            "(stderr suppressed to protect secret material)"
        )
    try:
        payload = json.loads(result.stdout or "")
    except json.JSONDecodeError:
        return None, "credential response was not valid JSON"
    if not isinstance(payload, dict):
        return None, "credential response was not an object"
    value = payload.get("value")
    if not isinstance(value, str) or not value.strip():
        return None, f"credential {namespace}/{name} has no value"
    return value.strip(), None


__all__ = ["load_credential"]
