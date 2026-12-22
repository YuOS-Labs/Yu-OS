#!/usr/bin/env python3
"""Discover and cache icons from running AppImage mounts for the Panel Dock."""

import hashlib
import json
import os
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlparse


CACHE_DIR = Path.home() / ".cache" / "yuos" / "runtime-icons"
INDEX_FILE = CACHE_DIR / "index.json"


def xdg_data_home() -> Path:
    raw = os.environ.get("XDG_DATA_HOME", "").strip()
    return Path(raw) if raw else Path.home() / ".local" / "share"


def escape_desktop_exec_arg(path: str) -> str:
    escaped = (
        path.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("`", "\\`")
        .replace("$", "\\$")
        .replace("%", "%%")
    )
    return f'"{escaped}"'


def clean_desktop_value(value: str) -> str:
    return re.sub(r"[\r\n\x00]+", " ", value or "").strip()


def appimage_desktop_id(raw_key: str, fallback_seed: str) -> str:
    slug = re.sub(r"[^a-z0-9._-]+", "-", (raw_key or "").lower()).strip("._-")
    if not slug:
        slug = hashlib.sha256(fallback_seed.encode("utf-8")).hexdigest()[:12]
    return f"yuos-appimage-{slug[:80]}"


def key_variants(raw: str) -> set[str]:
    text = (raw or "").strip()
    if not text:
        return set()
    lower = text.lower()
    if lower.endswith(".desktop"):
        lower = lower[:-8]
    slug = re.sub(r"\s+", "-", lower).strip("-")
    compact = re.sub(r"[^a-z0-9]+", "", lower)
    out = {lower}
    if slug:
        out.add(slug)
    if compact:
        out.add(compact)
    return out


def appimage_stem(raw_path: str) -> str:
    name = Path(raw_path).name
    name = re.sub(r"\.appimage$", "", name, flags=re.IGNORECASE)
    # Strip trailing arch / version suffixes like -1.0.106-x86_64 or _x86_64
    cleaned = re.sub(r"[-_](?:v?\d[\w.+~-]*|x86_64|amd64|aarch64|arm64).*$", "", name, flags=re.IGNORECASE)
    return cleaned or name


def parse_desktop(path: Path) -> dict[str, str]:
    info: dict[str, str] = {"stem": path.stem}
    in_entry = False
    try:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return info
    for line in lines:
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if stripped.startswith("[") and stripped.endswith("]"):
            in_entry = stripped == "[Desktop Entry]"
            continue
        if not in_entry or "=" not in stripped:
            continue
        k, v = stripped.split("=", 1)
        k = k.strip()
        v = v.strip()
        if k in ("Name", "Comment", "Categories", "Terminal", "StartupWMClass", "Icon", "Exec") and k not in info and v:
            info[k] = v
    return info


def extract_exec_basename(exec_val: str) -> str:
    for token in exec_val.split():
        token = token.strip("\"'")
        if not token or token == "env" or "=" in token or token.startswith("%"):
            continue
        return Path(token).name
    return ""


def detect_ext(path: Path, data: bytes) -> str:
    suffix = path.suffix.lower()
    if suffix in (".svg", ".png", ".webp", ".jpg", ".jpeg", ".ico"):
        return suffix
    head = data[:256].lstrip()
    if head.startswith(b"<svg") or head.startswith(b"<?xml") or b"<svg" in head:
        return ".svg"
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return ".png"
    return ".png"


def find_icon_file(appdir: Path, icon_name: str) -> Path | None:
    candidates: list[Path] = [appdir / ".DirIcon"]
    if icon_name:
        clean = Path(icon_name).name
        stem = Path(clean).stem if Path(clean).suffix.lower() in (".svg", ".png") else clean
        candidates.extend([
            appdir / clean,
            appdir / f"{stem}.svg",
            appdir / f"{stem}.png",
        ])
        for size in ("scalable", "512x512", "256x256", "128x128", "64x64"):
            base = appdir / "usr" / "share" / "icons" / "hicolor" / size / "apps"
            candidates.extend([base / f"{stem}.svg", base / f"{stem}.png", base / clean])

    # Resolving these paths would drop the /proc/<pid>/root they are read through.
    for cand in candidates:
        try:
            if cand.is_file() and cand.stat().st_size > 0:
                return cand
        except OSError:
            continue

    try:
        for ext in ("*.svg", "*.png"):
            for item in sorted(appdir.glob(ext)):
                if item.is_file() and item.stat().st_size > 0:
                    return item
    except OSError:
        pass
    return None


def write_if_changed(dest: Path, content: bytes) -> bool:
    dest.parent.mkdir(parents=True, exist_ok=True)
    try:
        if dest.is_file() and dest.read_bytes() == content:
            return True
        tmp = dest.parent / f".{dest.name}.{os.getpid()}.tmp"
        tmp.write_bytes(content)
        tmp.replace(dest)
        return True
    except OSError:
        return False


def install_xdg_icon(icon_name: str, icon_path: Path) -> str | None:
    try:
        data = icon_path.read_bytes()
    except OSError:
        return None
    if not data:
        return None
    ext = detect_ext(icon_path, data)
    subdir = "scalable" if ext == ".svg" else "256x256"
    dest = xdg_data_home() / "icons" / "hicolor" / subdir / "apps" / f"{icon_name}{ext}"
    if not write_if_changed(dest, data):
        return None
    return dest.as_uri()


def integrate_appimage(
    appimage_raw: str,
    desktop_infos: list[dict[str, str]],
    icon_file: Path | None,
    primary_key: str,
) -> tuple[str, str | None] | None:
    abs_path = os.path.abspath(appimage_raw)
    img_path = Path(abs_path)
    if (
        abs_path.startswith("/tmp/.mount_")
        or not img_path.is_file()
        or not os.access(img_path, os.X_OK)
    ):
        return None

    info = desktop_infos[0] if desktop_infos else {}
    wm_class = clean_desktop_value(
        info.get("StartupWMClass")
        or extract_exec_basename(info.get("Exec", ""))
        or primary_key
    )
    desktop_id = appimage_desktop_id(wm_class or primary_key, abs_path)

    icon_uri = install_xdg_icon(desktop_id, icon_file) if icon_file else None

    name = clean_desktop_value(info.get("Name") or appimage_stem(abs_path) or wm_class or desktop_id)
    comment = clean_desktop_value(info.get("Comment", ""))
    categories = clean_desktop_value(info.get("Categories", ""))
    terminal = "true" if info.get("Terminal", "").lower() == "true" else "false"

    lines = [
        "[Desktop Entry]",
        "Version=1.0",
        "Type=Application",
        f"Name={name}",
    ]
    if comment:
        lines.append(f"Comment={comment}")
    lines.append(f"Exec={escape_desktop_exec_arg(abs_path)} %U")
    if icon_uri:
        lines.append(f"Icon={desktop_id}")
    if wm_class:
        lines.append(f"StartupWMClass={wm_class}")
    if categories:
        lines.append(f"Categories={categories}")
    lines.extend([
        f"Terminal={terminal}",
        "NoDisplay=false",
        f"X-YuOS-AppImage={clean_desktop_value(abs_path)}",
        "",
    ])

    desktop_dest = xdg_data_home() / "applications" / f"{desktop_id}.desktop"
    write_if_changed(desktop_dest, "\n".join(lines).encode("utf-8"))
    return desktop_id, icon_uri


def cache_icon(safe_key: str, icon_path: Path) -> str | None:
    try:
        data = icon_path.read_bytes()
    except OSError:
        return None
    if not data:
        return None
    ext = detect_ext(icon_path, data)
    slug = re.sub(r"[^a-z0-9._-]+", "-", safe_key.lower()).strip("-")
    if not slug:
        slug = hashlib.sha256(data).hexdigest()[:16]
    slug = slug[:80]
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    dest = CACHE_DIR / f"{slug}{ext}"
    try:
        if not dest.is_file() or dest.read_bytes() != data:
            tmp = CACHE_DIR / f".{slug}.{os.getpid()}.tmp"
            tmp.write_bytes(data)
            tmp.replace(dest)
    except OSError:
        return None
    return dest.as_uri()


def discover_appdirs() -> list[tuple[Path, list[str]]]:
    uid = os.getuid()
    mounts: dict[Path, tuple[Path, list[str]]] = {}
    proc = Path("/proc")
    try:
        for entry in proc.iterdir():
            if not entry.name.isdigit():
                continue
            try:
                if entry.stat().st_uid != uid:
                    continue
                raw = (entry / "environ").read_bytes()
            except OSError:
                continue
            appdir_val = ""
            appimage_val = ""
            for kv in raw.split(b"\x00"):
                if kv.startswith(b"APPDIR="):
                    appdir_val = kv[7:].decode("utf-8", errors="ignore").strip()
                elif kv.startswith(b"APPIMAGE="):
                    appimage_val = kv[9:].decode("utf-8", errors="ignore").strip()
            if appdir_val:
                # An AppImage started from the terminal has a private /tmp.
                p = entry / "root" / appdir_val.lstrip("/")
                if p.is_dir():
                    _, imgs = mounts.setdefault(Path(appdir_val), (p, []))
                    if appimage_val and appimage_val not in imgs:
                        imgs.append(appimage_val)
    except OSError:
        pass

    tmp_dir = Path("/tmp")
    try:
        for item in tmp_dir.iterdir():
            if item.name.startswith(".mount_") and item.is_dir():
                mounts.setdefault(item, (item, []))
    except OSError:
        pass

    return list(mounts.values())


def load_existing_index() -> dict[str, str]:
    result: dict[str, str] = {}
    try:
        raw = json.loads(INDEX_FILE.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            for k, v in raw.items():
                if isinstance(k, str) and isinstance(v, str) and v.startswith("file://"):
                    local = Path(unquote(urlparse(v).path))
                    if local.is_file() and local.stat().st_size > 0:
                        result[k] = v
    except (OSError, ValueError):
        pass
    return result


def main() -> None:
    mapping = load_existing_index()

    for appdir, appimages in discover_appdirs():
        desktop_infos: list[dict[str, str]] = []
        try:
            for item in sorted(appdir.glob("*.desktop")):
                if item.is_file():
                    desktop_infos.append(parse_desktop(item))
        except OSError:
            pass

        icon_name = ""
        keys: set[str] = set()
        primary_key = ""
        for info in desktop_infos:
            if not icon_name and info.get("Icon"):
                icon_name = info["Icon"]
            for field in ("StartupWMClass", "Name", "stem"):
                val = info.get(field, "")
                if val:
                    if not primary_key:
                        primary_key = val
                    keys.update(key_variants(val))
            exec_base = extract_exec_basename(info.get("Exec", ""))
            if exec_base:
                keys.update(key_variants(exec_base))

        for img in appimages:
            stem = appimage_stem(img)
            if stem:
                if not primary_key:
                    primary_key = stem
                keys.update(key_variants(stem))
            base = Path(img).stem
            if base:
                keys.update(key_variants(base))

        if not primary_key:
            primary_key = appdir.name

        icon_file = find_icon_file(appdir, icon_name)
        if not appdir.is_dir():
            continue  # The App exited while it was being read.
        uri = None
        for img in appimages:
            integrated = integrate_appimage(img, desktop_infos, icon_file, primary_key)
            if integrated:
                desktop_id, xdg_uri = integrated
                keys.update(key_variants(desktop_id))
                if xdg_uri and not uri:
                    uri = xdg_uri
        if not uri and icon_file:
            uri = cache_icon(primary_key, icon_file)
        if not uri:
            continue
        for k in keys:
            mapping[k] = uri

    try:
        CACHE_DIR.mkdir(parents=True, exist_ok=True)
        tmp = CACHE_DIR / f".index.{os.getpid()}.tmp"
        tmp.write_text(json.dumps(mapping, ensure_ascii=False), encoding="utf-8")
        tmp.replace(INDEX_FILE)
    except OSError:
        pass

    sys.stdout.write(json.dumps(mapping, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
