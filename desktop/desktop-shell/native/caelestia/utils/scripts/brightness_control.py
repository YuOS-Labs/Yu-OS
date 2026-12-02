"""Control display brightness directly via sysfs/logind."""

import glob
import json
import os
from pathlib import Path
import re
import subprocess
import sys


def read_status() -> dict:
    backlights = []
    for raw in sorted(glob.glob("/sys/class/backlight/*")):
        path = Path(raw)
        try:
            current = int((path / "brightness").read_text().strip())
            maximum = int((path / "max_brightness").read_text().strip())
        except (OSError, ValueError):
            continue
        if maximum <= 0:
            continue
        percent = max(1, min(100, round(current * 100 / maximum)))
        backlights.append({
            "name": path.name,
            "current": current,
            "maximum": maximum,
            "percent": percent,
        })
    outputs = []
    try:
        proc = subprocess.run(
            ["/usr/bin/hyprctl", "-j", "monitors"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, timeout=2, check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            for item in json.loads(proc.stdout):
                if isinstance(item, dict) and item.get("name"):
                    outputs.append({"name": item["name"]})
    except Exception:
        pass
    if not outputs and backlights:
        outputs = [{"name": "eDP-1"}]
    return {"outputs": outputs, "backlights": backlights}


def set_brightness(device: str, percent: int) -> dict:
    path = Path("/sys/class/backlight") / device
    try:
        maximum = int((path / "max_brightness").read_text().strip())
    except (OSError, ValueError):
        maximum = 100
    value = max(1, min(maximum, round(maximum * percent / 100)))
    applied = False
    if os.path.exists("/usr/bin/busctl"):
        proc = subprocess.run(
            [
                "/usr/bin/busctl", "--system", "call",
                "org.freedesktop.login1", "/org/freedesktop/login1/session/auto",
                "org.freedesktop.login1.Session", "SetBrightness",
                "ssu", "backlight", device, str(value),
            ],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=3, check=False,
        )
        applied = proc.returncode == 0
    if not applied and os.path.exists("/usr/bin/brightnessctl"):
        proc = subprocess.run(
            ["/usr/bin/brightnessctl", "-d", device, "set", f"{percent}%"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=3, check=False,
        )
        applied = proc.returncode == 0
    if not applied:
        try:
            (path / "brightness").write_text(str(value))
        except OSError:
            pass
    return {"after": read_status()}


def main(args: list[str]) -> int:
    if args == ["status"]:
        print(json.dumps(read_status()))
        return 0
    if (
        len(args) == 3 and args[0] == "brightness"
        and re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}", args[1])
        and re.fullmatch(r"[1-9][0-9]?|100", args[2])
    ):
        print(json.dumps(set_brightness(args[1], int(args[2]))))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

