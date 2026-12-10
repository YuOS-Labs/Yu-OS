"""Send closed desktop requests through the authenticated OS service."""

import json
import re
import sys
import time

if "/usr/lib/yuos/python" not in sys.path:
    sys.path.insert(0, "/usr/lib/yuos/python")

from yuos_sdk.generated import encode_wire_json
from yuos_sdk.kernel import (
    KernelDenied,
    KernelUnavailable,
    call_json_with_stdin_binary,
)


APP_ID_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,254}")
WIDGET_ID_RE = re.compile(r"[a-z][a-z0-9_-]{0,63}")


WINDOW_RE = re.compile(r"[0-9a-f]{32}:[1-9][0-9]{0,19}")
WORKSPACE_RE = re.compile(r"[1-9][0-9]{0,9}|r[-+]1|(?:special|name):[A-Za-z0-9_-]{1,70}")
ACTIONS = {
    "launch": (("--app-id", APP_ID_RE),),
    "focus-workspace": (("--workspace", WORKSPACE_RE),),
    "toggle-special": (("--workspace", WORKSPACE_RE),),
    "move-window": (("--identifier", WINDOW_RE), ("--workspace", WORKSPACE_RE)),
    "focus": (("--identifier", WINDOW_RE),),
    "close": (("--identifier", WINDOW_RE),),
    "toggle-floating": (("--identifier", WINDOW_RE),),
    "toggle-pin": (("--identifier", WINDOW_RE),),
    "widget-catalog": (),
    "widget-call": (("--app-id", APP_ID_RE), ("--widget-id", WIDGET_ID_RE)),
}


def request(arguments: list[str]) -> dict:
    action = arguments[0] if arguments else ""
    fields = ACTIONS.get(action)
    if fields is None or len(arguments) != 1 + 2 * len(fields):
        raise ValueError("Invalid desktop action arguments")
    for (flag, pattern), actual, value in zip(fields, arguments[1::2], arguments[2::2]):
        if flag != actual or pattern.fullmatch(value) is None:
            raise ValueError(f"{flag} must be a literal desktop identifier")
    if action == "widget-catalog":
        command = ["__desktop-widget", "catalog"]
        payload = b""
    elif action == "widget-call":
        command = ["__desktop-widget", "call", arguments[2], arguments[4]]
        line = sys.stdin.buffer.readline(128 * 1024 + 1)
        if len(line) > 128 * 1024:
            raise ValueError("Widget action request exceeds 128 KiB")
        try:
            request_data = json.loads(line) if line else {}
        except (UnicodeDecodeError, ValueError) as error:
            raise ValueError("Widget action request must be a JSON object") from error
        if not isinstance(request_data, dict) or set(request_data) - {
            "action_id", "arguments", "open_uri", "open_home"
        }:
            raise ValueError("Widget action request has invalid fields")
        action_id = request_data.get("action_id")
        action_arguments = request_data.get("arguments", {})
        if action_id is not None and (
            not isinstance(action_id, str) or WIDGET_ID_RE.fullmatch(action_id) is None
        ):
            raise ValueError("Widget action ID is invalid")
        if not isinstance(action_arguments, dict):
            raise ValueError("Widget action arguments must be an object")
        open_uri = request_data.get("open_uri")
        open_home = request_data.get("open_home", False)
        if (open_uri is not None and not isinstance(open_uri, str)) or not isinstance(open_home, bool):
            raise ValueError("Widget link request has invalid fields")
        if open_home and (open_uri is not None or action_id is not None):
            raise ValueError("Widget home request cannot include a route or action")
        payload = encode_wire_json(request_data).encode("utf-8")
    else:
        command = ["__desktop", *arguments]
        payload = b""
    return call_json_with_stdin_binary(
        "/usr/local/bin/yu",
        command,
        payload,
        deadline_unix_ms=time.time_ns() // 1_000_000
        + (45_000 if action in ("launch", "widget-call") else 9_000),
    )


def main(arguments: list[str]) -> int:
    try:
        result = request(arguments)
    except (ValueError, KernelDenied, KernelUnavailable) as error:
        print(encode_wire_json({"ok": False, "error": str(error)}))
        return 1
    print(encode_wire_json({"ok": True, "result": result}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
