"""The App's language and its translated text.

As on macOS, the system decides the language and the App ships its
translations. Put them in ``locales/<language>.json`` beside ``app.json``; each
file maps the English text written in the code to that language::

    {"Save": "保存", "{count} files selected": "已选择 {count} 个文件"}

    from yuos_sdk.i18n import localized

    localized("Save")
    localized("{count} files selected", count=3)

Text without a translation stays in English. A change of the system language
applies the next time the App starts.
"""

from __future__ import annotations

import functools
import json
import os
import re
from pathlib import Path

__all__ = ["language", "localized", "preferred_languages"]


@functools.cache
def _catalog() -> tuple[str, dict[str, str]]:
    directory = Path(os.environ.get("YUOS_APP_MANIFEST") or "app.json").parent / "locales"
    available = sorted({"en", *(path.stem for path in directory.glob("*.json"))})
    chosen = "en"
    for wanted in preferred_languages():
        exact = [tag for tag in available if tag.lower() == wanted.lower()]
        base = wanted.lower().split("-")[0]
        matches = exact or [tag for tag in available if tag.lower().split("-")[0] == base]
        if matches:
            chosen = matches[0]
            break
    path = directory / f"{chosen}.json"
    return chosen, json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}


def preferred_languages() -> list[str]:
    """Return the user's languages as BCP 47 tags such as ``zh-CN``, most wanted first."""
    names = ("LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG")
    value = next((os.environ[name] for name in names if os.environ.get(name)), "")
    tags = (re.split(r"[.@]", tag)[0].replace("_", "-") for tag in value.split(":"))
    return [tag for tag in tags if tag not in ("", "C", "POSIX")]


def language() -> str:
    """Return the language the App is shown in.

    This is the first of the user's languages the App has a translation for,
    otherwise ``en``.
    """
    return _catalog()[0]


def localized(text: str, /, **values: object) -> str:
    """Return ``text`` in the App's language, with its ``{name}`` placeholders filled in."""
    message = _catalog()[1].get(text, text)
    return re.sub(r"\{(\w+)\}", lambda match: str(values.get(match[1], match[0])), message)
