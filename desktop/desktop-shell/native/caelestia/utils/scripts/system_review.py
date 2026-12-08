"""Bridge pending OS approvals to the desktop shell; the OS helper owns every decision."""

import json
import subprocess
import sys
import time

USER_HELPER = "/usr/local/bin/yuos-approval-helper"
ADMIN_HELPER = "/usr/local/bin/yuos-admin-approval-helper"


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
    helper = ADMIN_HELPER if admin == "true" else USER_HELPER
    result = subprocess.run(
        ["pkexec", "--disable-internal-agent", helper, "--system-review-json"],
        input=decision,
        capture_output=True,
        text=True,
    )
    print(json.dumps({"ok": result.returncode == 0, "error": result.stderr.strip()[-400:]}), flush=True)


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
