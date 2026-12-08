#!/usr/bin/env python3
from datetime import datetime
import glob
import io
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys


def set_topbar_capture_hidden(hidden: bool) -> None:
    rt = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    socks = [f"{rt}/hypr/{sig}/.socket.sock"] if sig else glob.glob(f"{rt}/hypr/*/.socket.sock")
    flag = "true" if hidden else "false"
    cmd = f"/eval if _G.__yuos_topbar_noshare then _G.__yuos_topbar_noshare:set_enabled({flag}) end".encode()
    for path in socks:
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                s.settimeout(0.25)
                s.connect(path)
                s.sendall(cmd)
                s.recv(64)
            return
        except OSError:
            continue


def capture_one(index: int, screen: str, out_dir: Path) -> tuple[str, str]:
    safe = re.sub(r"[^A-Za-z0-9_.-]+", "_", screen or "screen")
    target = out_dir / f"{index}_{safe}.png"
    cmd = ["/usr/bin/grim", "-t", "png", "-l", "0"]
    if screen:
        cmd.extend(["-o", screen])
    cmd.append(str(target))
    result = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if result.returncode != 0:
        raise RuntimeError(result.stderr.strip() or f"grim failed for {screen or 'default'}")
    return screen, str(target)


def cmd_freeze(args: list[str]) -> int:
    if not args:
        print("missing output directory", file=sys.stderr)
        return 1
    out_dir = Path(args[0])
    screens = args[1:] or [""]
    os.makedirs(out_dir, mode=0o700, exist_ok=True)
    set_topbar_capture_hidden(False)
    try:
        if len(screens) == 1:
            k, v = capture_one(0, screens[0], out_dir)
            mapping = {k: v}
        else:
            from concurrent.futures import ThreadPoolExecutor

            with ThreadPoolExecutor(max_workers=len(screens)) as pool:
                futures = [pool.submit(capture_one, i, s, out_dir) for i, s in enumerate(screens)]
                mapping = dict(f.result() for f in futures)
    except Exception as exc:
        shutil.rmtree(out_dir, ignore_errors=True)
        print(str(exc), file=sys.stderr)
        return 1
    finally:
        set_topbar_capture_hidden(True)
    print(json.dumps(mapping))
    return 0


def screenshots_dir() -> Path:
    home = os.environ.get("YUOS_OWNER_HOME") or os.environ.get("HOME") or str(Path.home())
    dest_dir = Path(home) / "Pictures" / "Screenshots"
    dest_dir.mkdir(parents=True, exist_ok=True)
    return dest_dir


def unique_output_path(dest_dir: Path) -> Path:
    stem = datetime.now().strftime("Screenshot_%Y-%m-%d_%H-%M-%S")
    candidate = dest_dir / f"{stem}.png"
    suffix = 2
    while candidate.exists():
        candidate = dest_dir / f"{stem}_{suffix}.png"
        suffix += 1
    return candidate


def copy_to_clipboard(png_bytes: bytes) -> None:
    proc = subprocess.Popen(
        ["/usr/bin/wl-copy", "--type", "image/png"],
        stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    proc.communicate(png_bytes)


def cmd_crop(args: list[str]) -> int:
    if len(args) < 8:
        print("usage: crop <src> <tmp_dir> <x> <y> <w> <h> <logical_w> <logical_h>", file=sys.stderr)
        return 1
    src = Path(args[0])
    tmp_dir = Path(args[1])
    x, y, w, h, logical_w, logical_h = (float(v) for v in args[2:8])
    try:
        from PIL import Image

        with Image.open(src) as img:
            if w > 0 and h > 0 and logical_w > 0 and logical_h > 0:
                sx = img.width / logical_w
                sy = img.height / logical_h
                x0 = max(0, min(img.width - 1, round(x * sx)))
                y0 = max(0, min(img.height - 1, round(y * sy)))
                x1 = max(x0 + 1, min(img.width, round((x + w) * sx)))
                y1 = max(y0 + 1, min(img.height, round((y + h) * sy)))
                cropped = img.crop((x0, y0, x1, y1))
            else:
                cropped = img.copy()

        buf = io.BytesIO()
        cropped.save(buf, format="PNG")
        png_bytes = buf.getvalue()

        out_path = unique_output_path(screenshots_dir())
        out_path.write_bytes(png_bytes)
        copy_to_clipboard(png_bytes)
        print(str(out_path))
        return 0
    except Exception as exc:
        print(str(exc), file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)


def cmd_cleanup(args: list[str]) -> int:
    if args:
        shutil.rmtree(args[0], ignore_errors=True)
    return 0


def main() -> int:
    if len(sys.argv) < 2:
        print("missing subcommand", file=sys.stderr)
        return 1
    sub = sys.argv[1]
    rest = sys.argv[2:]
    if sub == "freeze":
        return cmd_freeze(rest)
    if sub == "crop":
        return cmd_crop(rest)
    if sub == "cleanup":
        return cmd_cleanup(rest)
    print(f"unknown subcommand: {sub}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
