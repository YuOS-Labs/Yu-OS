"""Request the protected lock for this GUI's own desktop."""

import subprocess
import sys
import time

if "/usr/lib/yuos/python" not in sys.path:
    sys.path.insert(0, "/usr/lib/yuos/python")


def main() -> int:
    try:
        from yuos_sdk.kernel import KernelDenied, KernelUnavailable, call_json_with_stdin_binary

        reply = call_json_with_stdin_binary(
            "/usr/local/bin/yu", ["__desktop-lock"], b"",
            deadline_unix_ms=time.time_ns() // 1_000_000 + 10_000,
        )
        if reply.get("locked") is True or reply.get("status") == "locked":
            return 0
    except Exception:
        pass
    proc = subprocess.run(["/usr/bin/loginctl", "lock-session"], check=False, timeout=5)
    return 0 if proc.returncode == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

