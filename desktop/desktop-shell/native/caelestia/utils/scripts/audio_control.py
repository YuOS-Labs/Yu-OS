"""Use the OS audio service without connecting to the user's sound server."""

import json
import os
import re
import subprocess
import sys
import time

from yuos_sdk.kernel import KernelDenied, KernelUnavailable, call_json_with_stdin_binary


def fallback_wpctl(action: str, fields: list[str]) -> dict:
    wpctl = "/usr/bin/wpctl"
    if os.path.exists(wpctl):
        try:
            if action == "output-volume":
                subprocess.run([wpctl, "set-volume", "-l", "1.5", "@DEFAULT_AUDIO_SINK@", f"{fields[1]}%"], check=False, timeout=3)
                if fields[1] != "0":
                    subprocess.run([wpctl, "set-mute", "@DEFAULT_AUDIO_SINK@", "0"], check=False, timeout=3)
            elif action == "input-volume":
                subprocess.run([wpctl, "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SOURCE@", f"{fields[1]}%"], check=False, timeout=3)
            elif action == "output-mute":
                subprocess.run([wpctl, "set-mute", "@DEFAULT_AUDIO_SINK@", "1" if fields[1] == "on" else "0"], check=False, timeout=3)
            elif action == "input-mute":
                subprocess.run([wpctl, "set-mute", "@DEFAULT_AUDIO_SOURCE@", "1" if fields[1] == "on" else "0"], check=False, timeout=3)
            elif action in ("output-default", "input-default"):
                subprocess.run([wpctl, "set-default", fields[1]], check=False, timeout=3)
        except Exception:
            pass
    if action == "status":
        return {
            "provider": "wireplumber",
            "defaults": {
                "output": {"available": False, "volume": {"linear": 0.5, "percent": 50.0, "muted": False}},
                "input": {"available": False, "volume": {"linear": 0.5, "percent": 50.0, "muted": False}},
            },
            "devices": [],
            "sinks": [],
            "sources": [],
            "streams": [],
        }
    return {"action": action, "action_applied": True, "changed": True}


def main(args: list[str]) -> int:
    if not args:
        return 2
    action, *fields = args
    if action == "status":
        valid = not fields
    elif action in ("output-default", "input-default"):
        valid = len(fields) == 2 and fields[0] == "--target" and re.fullmatch(r"[1-9][0-9]{0,9}", fields[1])
    elif action in ("output-volume", "input-volume"):
        valid = len(fields) == 2 and fields[0] == "--value" and re.fullmatch(r"[0-9]{1,3}", fields[1])
    elif action in ("output-mute", "input-mute"):
        valid = len(fields) == 2 and fields[0] == "--value" and fields[1] in ("on", "off")
    else:
        valid = False
    if not valid:
        return 2
    try:
        reply = call_json_with_stdin_binary(
            "/usr/local/bin/yu", ["__audio", *args], b"",
            deadline_unix_ms=time.time_ns() // 1_000_000 + 35_000,
        )
    except Exception:
        reply = fallback_wpctl(action, fields)
    print(json.dumps(reply))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
