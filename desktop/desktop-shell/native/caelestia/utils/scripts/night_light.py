"""Toggle Yu OS Night Light (Hyprland screen shader) in sync with Settings."""

import glob
import json
import os
from pathlib import Path
import socket
import sys

MODES = ("off", "on", "schedule")
WARMTH = (
    (1.00, 0.93, 0.85),
    (1.00, 0.85, 0.70),
    (1.00, 0.76, 0.54),
    (1.00, 0.66, 0.38),
)
MARKER = "-- yuos-night-light"


def hypr_dir() -> Path:
    return Path.home() / ".config" / "hypr"


def read_state() -> tuple[str, int]:
    try:
        data = json.loads((hypr_dir() / "yuos-night-light.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        data = {}
    mode = data.get("mode") if isinstance(data, dict) else None
    if mode not in MODES:
        mode = "off"
    warmth = data.get("warmth", 1) if isinstance(data, dict) else 1
    try:
        warmth = max(0, min(3, int(warmth)))
    except (TypeError, ValueError):
        warmth = 1
    return mode, warmth


def hypr_socket_path() -> str:
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if sig:
        candidate = os.path.join(runtime, "hypr", sig, ".socket.sock")
        if os.path.exists(candidate):
            return candidate
    matches = sorted(glob.glob(os.path.join(runtime, "hypr", "*", ".socket.sock")))
    return matches[0] if matches else ""


def hypr_eval(code: str) -> None:
    path = hypr_socket_path()
    if not path:
        return
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(2.0)
        sock.connect(path)
        sock.sendall(f"eval {code}".encode("utf-8"))
        sock.shutdown(socket.SHUT_WR)
        sock.recv(4096)


def apply_night_light(mode: str, warmth: int) -> dict:
    directory = hypr_dir()
    directory.mkdir(parents=True, exist_ok=True)
    shader = directory / "yuos-night-light.frag"
    script = directory / "yuos-night-light.lua"
    r, g, b = WARMTH[warmth]

    shader.write_text(
        "#version 300 es\n"
        "precision highp float;\n"
        "in vec2 v_texcoord;\n"
        "uniform sampler2D tex;\n"
        "out vec4 fragColor;\n\n"
        "void main() {\n"
        "    vec4 color = texture(tex, v_texcoord);\n"
        f"    fragColor = vec4(color.rgb * vec3({r:.2f}, {g:.2f}, {b:.2f}), color.a);\n"
        "}\n",
        encoding="utf-8",
    )

    script.write_text(
        f'local shader = "{shader}"\n'
        f'local mode = "{mode}"\n'
        "_G.__yuos_night_light_last = nil\n"
        "_G.yuos_night_light = function()\n"
        '    local hour = tonumber(os.date("%H"))\n'
        '    local on = mode == "on" or (mode == "schedule" and (hour >= 19 or hour < 7))\n'
        '    if on == _G.__yuos_night_light_last or (not on and _G.__yuos_night_light_last == nil and mode == "off") then\n'
        "        return\n"
        "    end\n"
        "    _G.__yuos_night_light_last = on\n"
        '    hl.config({ decoration = { screen_shader = on and shader or "[[EMPTY]]" } })\n'
        "end\n"
        "_G.yuos_night_light()\n"
        "if not _G.__yuos_night_light_timer then\n"
        "    _G.__yuos_night_light_timer = true\n"
        '    hl.timer(function() _G.yuos_night_light() end, { timeout = 60000, type = "repeat" })\n'
        "end\n",
        encoding="utf-8",
    )

    state = {"mode": mode, "warmth": warmth}
    (directory / "yuos-night-light.json").write_text(json.dumps(state), encoding="utf-8")

    config = directory / "hyprland.lua"
    text = config.read_text(encoding="utf-8") if config.exists() else ""
    if MARKER not in text:
        line = f'pcall(dofile, "{script}") {MARKER}\n'
        sep = "" if (not text or text.endswith("\n")) else "\n"
        config.write_text(f"{text}{sep}{line}", encoding="utf-8")

    off = 'hl.config({ decoration = { screen_shader = "[[EMPTY]]" } })' if mode == "off" else ""
    hypr_eval(f'dofile("{script}") {off}')
    return state


def main() -> int:
    action = sys.argv[1] if len(sys.argv) > 1 else "status"
    mode, warmth = read_state()
    if action in ("on", "off", "schedule"):
        state = apply_night_light(action, warmth)
    else:
        state = {"mode": mode, "warmth": warmth}
    print(json.dumps(state))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
