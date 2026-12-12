"""EventKit-style OS Calendar & Task write surface for Yu OS Apps."""

from __future__ import annotations

import json
import os
import time
from collections.abc import Callable
from typing import Any, Literal, TypedDict

from .kernel import KernelUnavailable, call_json_with_stdin_binary


class InvitationApprovalRequired(TypedDict):
    status: Literal["approval_required"]
    approval_id: str


class InvitationApplied(TypedDict):
    status: Literal["applied"]
    event_id: str
    response: Literal["accepted", "tentative", "declined", "cancelled"]


class CalendarItemCreated(TypedDict):
    created: Literal[True]
    kind: Literal["event", "task"]
    id: str
    title: str
    object: Any


def _kernel_bin(binary: str | None) -> str:
    return binary if binary is not None else os.environ.get("YUOS_KERNEL_BIN", "/usr/local/bin/yu")


def _write_item(
    payload: dict[str, Any],
    *,
    deadline_unix_ms: int | None = None,
    check_cancelled: Callable[[], None] | None = None,
    binary: str | None = None,
) -> CalendarItemCreated:
    data = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(data) > 64 * 1024:
        raise ValueError("Calendar write request exceeds 64 KiB")
    result = call_json_with_stdin_binary(
        _kernel_bin(binary),
        ["__calendar_write"],
        data,
        deadline_unix_ms=(
            time.time_ns() // 1_000_000 + 30_000 if deadline_unix_ms is None else deadline_unix_ms
        ),
        check_cancelled=check_cancelled,
    )
    if (
        result.get("created") is True
        and result.get("kind") in ("event", "task")
        and isinstance(result.get("id"), str)
    ):
        return {
            "created": True,
            "kind": result["kind"],
            "id": result["id"],
            "title": str(result.get("title") or ""),
            "object": result.get("object"),
        }
    raise KernelUnavailable("Calendar returned no valid write receipt; outcome is indeterminate")


def create_event(
    title: str,
    *,
    start: str,
    end: str | None = None,
    description: str = "",
    location: str = "",
    deadline_unix_ms: int | None = None,
    check_cancelled: Callable[[], None] | None = None,
    binary: str | None = None,
) -> CalendarItemCreated:
    """Create a local Calendar event without reading existing calendar items."""
    payload: dict[str, Any] = {"kind": "event", "title": title, "start": start}
    if end is not None:
        payload["end"] = end
    if description:
        payload["description"] = description
    if location:
        payload["location"] = location
    return _write_item(
        payload,
        deadline_unix_ms=deadline_unix_ms,
        check_cancelled=check_cancelled,
        binary=binary,
    )


def create_task(
    title: str,
    *,
    notes: str = "",
    due: str | None = None,
    priority: Literal["high", "normal", "low"] | None = None,
    today: bool | None = None,
    tags: str | None = None,
    deadline_unix_ms: int | None = None,
    check_cancelled: Callable[[], None] | None = None,
    binary: str | None = None,
) -> CalendarItemCreated:
    """Create a local Todo task without reading existing tasks."""
    payload: dict[str, Any] = {"kind": "task", "title": title}
    if notes:
        payload["description"] = notes
    if due is not None:
        payload["due"] = due
    if priority is not None:
        payload["priority"] = priority
    if today is not None:
        payload["today"] = today
    if tags is not None:
        payload["tags"] = tags
    return _write_item(
        payload,
        deadline_unix_ms=deadline_unix_ms,
        check_cancelled=check_cancelled,
        binary=binary,
    )


def apply_invitation(
    ics: str,
    *,
    source_mailbox: str,
    organizer: str,
    response: Literal["accept", "tentative", "decline"] | None = None,
    approval_id: str | None = None,
    deadline_unix_ms: int | None = None,
    check_cancelled: Callable[[], None] | None = None,
    binary: str | None = None,
) -> InvitationApprovalRequired | InvitationApplied:
    """Request approval, then apply identical input with the returned approval ID.

    Only the protected owner approval UI can authorize the write. ``None``
    for ``response`` is only valid for a cancellation. No RSVP is sent.
    """
    if not 0 < len(ics.encode("utf-8")) <= 64 * 1024:
        raise ValueError("iCalendar data must be between 1 byte and 64 KiB")
    data = json.dumps(
        {
            "ics": ics,
            "source_mailbox": source_mailbox,
            "organizer": organizer,
            "response": response,
            "approval_id": approval_id,
        },
        ensure_ascii=False,
        separators=(",", ":"),
    ).encode("utf-8")
    if len(data) > 256 * 1024:
        raise ValueError("Calendar invitation request exceeds 256 KiB")
    result = call_json_with_stdin_binary(
        binary if binary is not None else os.environ.get("YUOS_KERNEL_BIN", "/usr/local/bin/yu"),
        ["__calendar_invitation"],
        data,
        deadline_unix_ms=(
            time.time_ns() // 1_000_000 + 45_000 if deadline_unix_ms is None else deadline_unix_ms
        ),
        check_cancelled=check_cancelled,
    )
    if result.get("status") == "approval_required" and isinstance(result.get("approval_id"), str):
        return {"status": "approval_required", "approval_id": result["approval_id"]}
    event_id = result.get("event_id")
    applied = result.get("response")
    if (
        result.get("status") == "applied"
        and isinstance(event_id, str)
        and applied in ("accepted", "tentative", "declined", "cancelled")
    ):
        return {"status": "applied", "event_id": event_id, "response": applied}
    raise KernelUnavailable("Calendar returned no valid invitation receipt; outcome is indeterminate")
