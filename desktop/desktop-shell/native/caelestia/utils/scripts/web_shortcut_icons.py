#!/usr/bin/env python3
"""Give browser-created website shortcuts the website's own icon.

Chromium-family browsers save website shortcuts with an icon that carries the
browser's logo badge. This replaces that icon with the largest icon the website
itself publishes (manifest, link icons or the conventional root paths).
"""

import hashlib
import json
import os
from html.parser import HTMLParser
from pathlib import Path
import struct
from urllib.parse import urljoin, urlparse
from urllib.request import Request, urlopen


BADGED_ICON_DIR = "/Web Shortcut Icons/"
USER_AGENT = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36"
MAX_BYTES = 4 * 1024 * 1024
MAX_CANDIDATES = 8


def xdg_data_home() -> Path:
    raw = os.environ.get("XDG_DATA_HOME", "").strip()
    return Path(raw) if raw else Path.home() / ".local" / "share"


def fetch(url: str) -> tuple[bytes, str] | None:
    try:
        with urlopen(Request(url, headers={"User-Agent": USER_AGENT}), timeout=8) as response:
            return response.read(MAX_BYTES), response.geturl()
    except Exception:
        return None


def declared_size(sizes: str) -> int:
    best = 0
    for token in (sizes or "").lower().split():
        if token == "any":
            return 1024
        width, _, height = token.partition("x")
        if width.isdigit() and height.isdigit():
            best = max(best, min(int(width), int(height)))
    return best


class IconLinks(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.icons: list[tuple[str, int]] = []
        self.manifest = ""

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag != "link":
            return
        values = {key: value or "" for key, value in attrs}
        rel = values.get("rel", "").lower().split()
        href = values.get("href", "").strip()
        if not href:
            return
        if "manifest" in rel:
            self.manifest = href
        elif "icon" in rel or "apple-touch-icon" in rel:
            self.icons.append((href, declared_size(values.get("sizes", ""))))


def ico_largest(data: bytes) -> tuple[bytes, int] | None:
    if len(data) < 6 or data[:4] != b"\x00\x00\x01\x00":
        return None
    count = struct.unpack_from("<H", data, 4)[0]
    best = None
    for index in range(count):
        offset = 6 + index * 16
        if offset + 16 > len(data):
            break
        width, height = data[offset] or 256, data[offset + 1] or 256
        size, start = struct.unpack_from("<II", data, offset + 8)
        if start + size <= len(data) and (best is None or min(width, height) > best[2]):
            best = (offset, start, min(width, height), size)
    if best is None:
        return None
    entry, start, pixels, size = best
    image = data[start:start + size]
    if image.startswith(b"\x89PNG"):
        return image, pixels
    header = struct.pack("<HHH", 0, 1, 1) + data[entry:entry + 12] + struct.pack("<I", 22)
    return header + image, pixels


def icon_image(data: bytes, hinted: int) -> tuple[bytes, str, int] | None:
    if data.startswith(b"\x89PNG\r\n\x1a\n") and len(data) >= 24:
        width, height = struct.unpack(">II", data[16:24])
        return data, ".png", min(width, height)
    if data[:4] == b"\x00\x00\x01\x00":
        largest = ico_largest(data)
        if largest is None:
            return None
        image, pixels = largest
        return image, ".png" if image.startswith(b"\x89PNG") else ".ico", pixels
    head = data[:512].lstrip().lower()
    if head.startswith(b"<svg") or (head.startswith(b"<?xml") and b"<svg" in head):
        return data, ".svg", 1024
    if data.startswith(b"\xff\xd8"):
        return data, ".jpg", hinted
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return data, ".webp", hinted
    return None


def candidates(page_url: str) -> list[tuple[str, int]]:
    page = fetch(page_url)
    found: list[tuple[str, int]] = []
    if page and urlparse(page[1]).hostname == urlparse(page_url).hostname:
        body, base = page
        links = IconLinks()
        try:
            links.feed(body.decode("utf-8", errors="replace"))
        except Exception:
            pass
        if links.manifest:
            manifest_url = urljoin(base, links.manifest)
            manifest = fetch(manifest_url)
            if manifest:
                try:
                    icons = json.loads(manifest[0]).get("icons", [])
                except (ValueError, AttributeError):
                    icons = []
                for icon in icons if isinstance(icons, list) else []:
                    if not isinstance(icon, dict) or not icon.get("src"):
                        continue
                    if "any" not in str(icon.get("purpose", "any")).split():
                        continue
                    found.append((urljoin(manifest[1], icon["src"]), declared_size(str(icon.get("sizes", "")))))
        found.extend((urljoin(base, href), size) for href, size in links.icons)
    found.extend([(urljoin(page_url, "/apple-touch-icon.png"), 180), (urljoin(page_url, "/favicon.ico"), 0)])
    unique: dict[str, int] = {}
    for url, size in found:
        if url.startswith(("http://", "https://")) and url not in unique:
            unique[url] = size
    return sorted(unique.items(), key=lambda item: -item[1])[:MAX_CANDIDATES]


def site_icon(page_url: str) -> tuple[bytes, str] | None:
    best = None
    for url, hinted in candidates(page_url):
        fetched = fetch(url)
        image = icon_image(fetched[0], hinted) if fetched else None
        if image and (best is None or image[2] > best[2]):
            best = image
    return (best[0], best[1]) if best else None


def shortcut_fields(path: Path) -> tuple[list[str], str, str] | None:
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeDecodeError):
        return None
    in_entry = False
    fields: dict[str, str] = {}
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("["):
            in_entry = stripped == "[Desktop Entry]"
        elif in_entry and "=" in stripped:
            key, value = stripped.split("=", 1)
            fields.setdefault(key.strip(), value.strip())
    url, icon = fields.get("URL", ""), fields.get("Icon", "")
    if url.startswith(("http://", "https://")) and BADGED_ICON_DIR in icon:
        return lines, url, icon
    return None


def replace_icon(path: Path, lines: list[str], icon_path: Path) -> None:
    in_entry = False
    out = []
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("["):
            in_entry = stripped == "[Desktop Entry]"
        elif in_entry and stripped.split("=", 1)[0].strip() == "Icon":
            line = f"Icon={icon_path}"
            in_entry = False
        out.append(line)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text("\n".join(out) + "\n", encoding="utf-8")
    tmp.replace(path)


def main() -> None:
    applications = xdg_data_home() / "applications"
    icon_dir = xdg_data_home() / "yuos" / "web-shortcut-icons"
    for path in sorted(applications.glob("*.desktop")):
        shortcut = shortcut_fields(path)
        if shortcut is None:
            continue
        lines, url, _ = shortcut
        icon = site_icon(url)
        if icon is None:
            continue
        data, ext = icon
        icon_dir.mkdir(parents=True, exist_ok=True)
        icon_path = icon_dir / f"{path.stem}-{hashlib.sha256(data).hexdigest()[:12]}{ext}"
        icon_path.write_bytes(data)
        replace_icon(path, lines, icon_path)


if __name__ == "__main__":
    main()
