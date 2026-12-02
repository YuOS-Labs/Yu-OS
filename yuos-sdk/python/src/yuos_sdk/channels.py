"""Control only the authenticated App's human-configured message channel."""

from __future__ import annotations

import json
import os
import sys
import time
from typing import Any, Callable

from .canonical_argv import parse_canonical_argv
from .kernel import call_json_with_stdin_binary
from .mcp import current_context


def control(
    action: str,
    *,
    event_id: str | None = None,
    text: str | None = None,
    confirm: bool | None = None,
    deadline_unix_ms: int | None = None,
    check_cancelled: Callable[[], None] | None = None,
    binary: str | None = None,
) -> dict[str, Any]:
    request: dict[str, Any] = {"action": action}
    for name, value in (("event_id", event_id), ("text", text), ("confirm", confirm)):
        if value is not None:
            request[name] = value
    data = json.dumps(request, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(data) > 20 * 1024:
        raise ValueError("channel control exceeds 20 KiB")
    return call_json_with_stdin_binary(
        binary if binary is not None else os.environ.get("YUOS_KERNEL_BIN", "/usr/local/bin/yu"),
        ["__channel", "control"], data,
        deadline_unix_ms=time.time_ns() // 1_000_000 + 30_000 if deadline_unix_ms is None else deadline_unix_ms,
        check_cancelled=check_cancelled,
    )


channels = sys.modules[__name__]


def run(platform: str, action: str, args: Any) -> dict[str, Any]:
    options: dict[str, Any] = {}
    if action == "reply":
        if isinstance(args, dict):
            event_id, text, confirm = args.get("event_id"), args.get("text"), args.get("confirm")
        elif isinstance(args, list):
            try:
                positionals, flags = parse_canonical_argv(args, bool_flags=("confirm",))
            except ValueError as error:
                return {"ok": False, "platform": platform, "error": str(error)}
            if len(positionals) < 2:
                return {"ok": False, "platform": platform, "error": "reply requires event_id and text"}
            event_id, text, confirm = positionals[0], " ".join(positionals[1:]), flags.get("confirm")
        else:
            return {"ok": False, "platform": platform, "error": "reply requires event_id, text and confirmation"}
        if confirm is not True and str(confirm).lower() != "true":
            return {"ok": False, "platform": platform, "error": "reply requires confirm=true"}
        text = " ".join(str(part) for part in text) if isinstance(text, list) else text
        options = {"event_id": event_id, "text": text, "confirm": True}
    try:
        context = current_context()
    except RuntimeError:
        context = None
    if context is not None:
        options.update(deadline_unix_ms=context.deadline_unix_ms, check_cancelled=context.raise_if_cancelled)
    try:
        return channels.control(action, **options)
    except Exception as error:
        result: dict[str, Any] = {"ok": False, "platform": platform, "error": str(error)}
        if getattr(error, "denial", None) is not None:
            result["denial"] = error.denial
        return result
