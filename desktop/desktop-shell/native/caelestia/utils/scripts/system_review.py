"""Bridge pending OS approvals to the desktop shell; the OS helper owns every decision."""

import json
from pathlib import Path
import subprocess
import sys
import time

USER_HELPER = "/usr/local/bin/yuos-approval-helper"
ADMIN_HELPER = "/usr/local/bin/yuos-admin-approval-helper"


def appstream_icon(app_id: str, app_name: str) -> str:
    terms = list(dict.fromkeys(value.strip() for value in (app_id, app_name) if value.strip()))
    components = []
    for term in terms:
        try:
            result = subprocess.run(
                ["appstreamcli", "search", term],
                capture_output=True,
                text=True,
                timeout=5,
            )
        except (OSError, subprocess.TimeoutExpired):
            continue
        if result.returncode != 0:
            continue
        for block in result.stdout.split("---"):
            fields = {}
            for line in block.splitlines():
                key, separator, value = line.partition(":")
                if separator:
                    fields[key.strip()] = value.strip()
            if fields.get("Icon"):
                components.append(fields)

    exact_id = app_id.strip().lower().removesuffix(".desktop")
    exact_name = app_name.strip().casefold()
    components.sort(
        key=lambda item: (
            item.get("Identifier", "").lower().removesuffix(".desktop") != exact_id,
            item.get("Name", "").casefold() != exact_name,
        )
    )
    if not components:
        return ""

    icon = components[0]["Icon"]
    icon_path = Path(icon)
    if icon_path.is_absolute():
        allowed_roots = (
            Path("/var/lib/app-info/icons"),
            Path("/usr/share/icons"),
            Path("/usr/share/pixmaps"),
        )
        try:
            resolved = icon_path.resolve(strict=True)
            if resolved.is_file() and any(resolved.is_relative_to(root.resolve()) for root in allowed_roots):
                return resolved.as_uri()
        except OSError:
            return ""
        return ""
    if icon_path.name != icon or icon_path.suffix.lower() not in {".png", ".svg", ".jpg", ".jpeg"}:
        return icon

    icons_root = Path("/var/lib/app-info/icons")
    try:
        for source in icons_root.iterdir():
            for size in ("128x128", "64x64"):
                candidate = source / size / icon_path.name
                if candidate.is_file():
                    return candidate.resolve().as_uri()
    except OSError:
        pass
    return icon


def pending() -> list:
    result = subprocess.run(["yu", "review", "pending"], capture_output=True, text=True)
    if result.returncode != 0:
        return []
    return json.loads(result.stdout or "{}").get("reviews", [])


def watch() -> None:
    last = None
    while True:
        reviews = [r for r in pending() if r.get("status") == "pending"]
        line = json.dumps({"reviews": reviews}, sort_keys=True)
        if line != last:
            print(line, flush=True)
            last = line
        time.sleep(1)


def decide(admin: str, decision: str) -> None:
    if admin != "true":
        # After this login authenticated once, Yu Agent decisions need no password.
        direct = subprocess.run(["yu", "review", "decide"], input=decision, capture_output=True, text=True)
        if direct.returncode == 0:
            print(json.dumps({"ok": True, "error": ""}), flush=True)
            return
        output = direct.stdout + direct.stderr
        if "privileged OS approval helper" not in output:
            print(json.dumps({"ok": False, "error": output.strip()[-400:]}), flush=True)
            return
    helper = ADMIN_HELPER if admin == "true" else USER_HELPER
    result = subprocess.run(
        ["pkexec", "--disable-internal-agent", helper, "--system-review-json"],
        input=decision,
        capture_output=True,
        text=True,
    )
    # 126: the person closed the password prompt, so the request just stays open.
    print(json.dumps({"ok": result.returncode in (0, 126), "error": result.stderr.strip()[-400:]}), flush=True)


def cancel(review_id: str, revision: str) -> None:
    result = subprocess.run(["yu", "review", "deny", review_id, revision], capture_output=True, text=True)
    print(json.dumps({"ok": result.returncode == 0, "error": result.stderr.strip()[-400:]}), flush=True)


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "watch":
        watch()
    elif command == "decide":
        decide(sys.argv[2], sys.argv[3])
    elif command == "cancel":
        cancel(sys.argv[2], sys.argv[3])
    elif command == "icon":
        print(json.dumps({"icon": appstream_icon(sys.argv[2], sys.argv[3])}), flush=True)
