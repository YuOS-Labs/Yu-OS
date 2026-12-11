"""Translate or rewrite the selected text through the desktop shell's AI gate."""

import json
import subprocess
import sys

if "/usr/lib/yuos/python" not in sys.path:
    sys.path.insert(0, "/usr/lib/yuos/python")

from yuos_sdk import ai

MAX_CHARS = 8000


def selected_text() -> str:
    try:
        result = subprocess.run(
            ["wl-paste", "--primary", "--no-newline", "--type", "text"],
            capture_output=True, text=True, timeout=2, check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return result.stdout.strip()[:MAX_CHARS] if result.returncode == 0 else ""


def main() -> int:
    action, detail = sys.argv[1], sys.argv[2].strip()
    if action == "custom" and not detail:
        print(json.dumps({"ok": False, "error": "no_prompt"}))
        return 0
    text = selected_text()
    if not text:
        print(json.dumps({"ok": False, "error": "no_selection"}))
        return 0
    if action == "rewrite":
        system = ("Rewrite the user's text so it reads clearly and naturally. Keep its meaning, "
                  "tone and language. Reply with only the rewritten text.")
    elif action == "custom":
        system = f"{detail}\nApply this instruction to the user's text. Reply with only the result."
    else:
        system = f"Translate the user's text into {detail}. Reply with only the translation."
    try:
        response = ai.chat(text, origin="user-input", system=system)
    except ai.AiError as error:
        print(json.dumps({"ok": False, "source": text, "error": str(error)}))
        return 0
    print(json.dumps({"ok": True, "source": text, "text": response.text.strip()}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
