"""Permission helper for Yu OS Python apps.

Every Python app should import this module and call ``policy.require()``
at the top of every operation that touches files, the network,
secrets, or anything else the kernel knows how to gate. The helper
shells out to the hidden policy bridge — the kernel's authoritative
enforcement entry point — so the answer here is exactly the same as
the answer the Rust side would give.

Typical usage::

    from yuos_sdk import policy

    def handle_rm(args):
        policy.require("fs.delete", path=args["path"])
        os.remove(args["path"])

If the user has not granted the requested capability, ``require()``
raises :class:`PermissionDenied`, which the app's top-level driver
turns into a structured JSON error for the agent.

Why a subprocess and not an in-process check?
---------------------------------------------

The Python app already runs inside a process the kernel spawned with
``YUOS_SESSION`` set, so the subprocess call inherits the session and
PID-ancestry context the kernel needs to validate the request.
Centralising the decision in the hidden policy bridge keeps the Python
helper tiny, removes any risk of the rules drifting between Rust and
Python, and gives audit / logging a single chokepoint.
"""

from __future__ import annotations

import os
import shutil
import subprocess
from typing import Any, Mapping, Optional

from yuos_sdk._transport import (
    WIRE_ARG,
    WireDenied,
    WireUnavailable,
    decode_response,
)


# Subprocess timeout for every shell-out to the hidden policy bridge. A hung
# child translates to PolicyUnavailable, which the caller can decide
# to treat as deny or warn-and-continue.
_DEFAULT_TIMEOUT_S = 60

_ALLOW_CACHE: dict[tuple[Any, ...], dict[str, Any]] = {}
_LAST_RUNNER: Any = subprocess.run


def clear_cache() -> None:
    """Clear the in-process allow decision cache."""
    _ALLOW_CACHE.clear()


# ---------------------------------------------------------------------------
# Exceptions
# ---------------------------------------------------------------------------


class PolicyError(Exception):
    """Base class for every error this module raises."""


class PermissionDenied(PolicyError):
    """The kernel refused the requested capability.

    ``denial`` holds the structured envelope returned by
    policy bridge — verb, requested scope, granted scopes,
    reason, hint — and is suitable for forwarding straight back to
    the caller as JSON.
    """

    def __init__(self, denial: Mapping[str, Any]):
        self.denial = dict(denial)
        super().__init__(self.denial.get("summary") or "permission denied")


class PolicyUnavailable(PolicyError):
    """The ``yu`` binary could not be invoked or returned garbage.

    This is distinct from :class:`PermissionDenied` so callers can
    decide whether a missing kernel implies "deny" (production) or
    "warn and continue" (dev tooling).
    """


# ---------------------------------------------------------------------------
# Public API
# ---------------------------------------------------------------------------


def require(
    verb: str,
    *,
    path: Optional[str] = None,
    host: Optional[str] = None,
    name: Optional[str] = None,
    self_ref: Optional[str] = None,
    wild: bool = False,
) -> None:
    """Check whether the current session may exercise ``verb``.

    Exactly one of ``path`` / ``host`` / ``name`` / ``self_ref`` /
    ``wild`` should be supplied. Unscoped verbs (``ui.notify``,
    ``time.delay`` …) take no keyword argument.

    Raises :class:`PermissionDenied` on deny, :class:`PolicyUnavailable`
    when the kernel cannot be reached. Returns ``None`` on allow.
    """
    decision = check(
        verb,
        path=path,
        host=host,
        name=name,
        self_ref=self_ref,
        wild=wild,
    )
    if decision.get("decision") != "allow":
        raise PermissionDenied(decision)


def check(
    verb: str,
    *,
    path: Optional[str] = None,
    host: Optional[str] = None,
    name: Optional[str] = None,
    self_ref: Optional[str] = None,
    wild: bool = False,
) -> dict:
    """Same as :func:`require` but returns the raw envelope instead of
    raising. Useful when an app wants to surface a "would-be-denied"
    notice without aborting.
    """
    global _LAST_RUNNER
    scope_args = tuple(
        _scope_flag(path=path, host=host, name=name, self_ref=self_ref, wild=wild)
    )
    yu_bin = _yu_binary()
    runner = subprocess.run
    if runner is not _LAST_RUNNER:
        _ALLOW_CACHE.clear()
        _LAST_RUNNER = runner

    call_id = _active_mcp_call_id()
    cache_key = (
        _cache_key(call_id, yu_bin, runner, verb, scope_args)
        if call_id is not None
        else None
    )
    if cache_key is not None:
        cached = _ALLOW_CACHE.get(cache_key)
        if cached is not None:
            return dict(cached)

    cmd = [yu_bin, WIRE_ARG, "__policy", "check", verb, *scope_args]

    try:
        proc = runner(
            cmd,
            capture_output=True,
            text=True,
            check=False,
            timeout=_DEFAULT_TIMEOUT_S,
        )
    except subprocess.TimeoutExpired as exc:
        raise PolicyUnavailable(
            f"policy check timed out after {_DEFAULT_TIMEOUT_S}s"
        ) from exc

    try:
        decision = decode_response(
            (proc.stdout or "").strip(),
            proc.returncode,
            "policy check",
        )
    except (WireDenied, WireUnavailable) as error:
        raise PolicyUnavailable(str(error)) from error

    if "decision" not in decision:
        raise PolicyUnavailable("policy check response omitted `decision`")
    if cache_key is not None and decision.get("decision") == "allow":
        _ALLOW_CACHE[cache_key] = dict(decision)
    return decision


def _active_mcp_call_id() -> Optional[str]:
    try:
        from yuos_sdk import mcp

        return mcp.current_context().call_id
    except Exception:
        return None


def _cache_key(
    call_id: str,
    yu_bin: str,
    runner: Any,
    verb: str,
    scope_args: tuple[str, ...],
) -> tuple[Any, ...]:
    try:
        st = os.stat(yu_bin)
        bin_sig: Optional[tuple[int, int, int]] = (
            st.st_mtime_ns,
            st.st_size,
            st.st_ino,
        )
    except OSError:
        bin_sig = None
    return (
        call_id,
        os.environ.get("YUOS_SESSION", ""),
        os.environ.get("YUOS_PERMS_MODE", ""),
        os.environ.get("YUOS_APP_ID", ""),
        yu_bin,
        bin_sig,
        id(runner),
        id(getattr(runner, "return_value", None)),
        id(getattr(runner, "side_effect", None)),
        verb,
        scope_args,
    )


# ---------------------------------------------------------------------------
# Internals
# ---------------------------------------------------------------------------


def _scope_flag(
    *,
    path: Optional[str],
    host: Optional[str],
    name: Optional[str],
    self_ref: Optional[str],
    wild: bool,
) -> list:
    supplied = [
        ("--path", path),
        ("--host", host),
        ("--name", name),
        ("--self", self_ref),
    ]
    supplied = [(flag, val) for flag, val in supplied if val is not None]
    if wild:
        supplied.append(("--wild", None))
    if len(supplied) > 1:
        raise TypeError(
            "require()/check() accept at most one of path / host / name / self_ref / wild"
        )
    if not supplied:
        return []
    flag, val = supplied[0]
    return [flag] if val is None else [flag, val]


def _yu_binary() -> str:
    """Locate the ``yu`` binary. Honours ``YUOS_KERNEL_BIN`` for tests."""
    override = os.environ.get("YUOS_KERNEL_BIN")
    if override:
        return override
    found = shutil.which("yu")
    if found is None:
        raise PolicyUnavailable(
            "the `yu` binary is not on PATH; cannot enforce permissions"
        )
    return found
