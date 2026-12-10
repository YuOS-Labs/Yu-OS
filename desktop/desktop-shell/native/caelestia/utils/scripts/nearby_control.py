"""Desktop Control Center bridge to Yu OS Nearby Sharing (`yu share`)."""

import json
import os
import subprocess
import sys


def run_yu_share(args: list[str], timeout: float = 75.0) -> dict:
    try:
        proc = subprocess.run(
            ["/usr/local/bin/yu", "share", *args],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"ok": False, "error": "Nearby radio request timed out."}
    except OSError as err:
        return {"ok": False, "error": str(err)}

    raw = (proc.stdout or "").strip()
    err_text = (proc.stderr or "").strip()
    if proc.returncode != 0:
        msg = err_text or raw or f"yu share {args[0]} failed ({proc.returncode})"
        return {"ok": False, "error": msg}

    if not raw:
        return {"ok": True, "view": None}

    try:
        parsed = json.loads(raw)
    except ValueError:
        return {"ok": False, "error": raw[:240]}

    if isinstance(parsed, dict) and "view" in parsed:
        return {"ok": True, "view": parsed["view"]}
    return {"ok": True, "view": parsed}


def pick_files() -> dict:
    try:
        import gi

        gi.require_version("Gtk", "4.0")
        from gi.repository import Gio, GLib, Gtk
    except Exception as err:
        return {"ok": False, "error": f"File chooser unavailable: {err}", "paths": []}

    result: dict = {"ok": True, "paths": []}
    loop = GLib.MainLoop()

    def on_done(dialog, res):
        try:
            files = dialog.open_multiple_finish(res)
            paths = []
            if files is not None:
                for i in range(files.get_n_items()):
                    item = files.get_item(i)
                    if item is not None:
                        p = item.get_path()
                        if p:
                            paths.append(p)
            result["paths"] = paths[:16]
        except GLib.Error as err:
            if err.code != Gtk.DialogError.DISMISSED:
                result["ok"] = False
                result["error"] = err.message
        finally:
            loop.quit()

    def on_activate(app):
        win = Gtk.Window(application=app)
        win.set_default_size(1, 1)
        win.set_decorated(False)
        win.set_opacity(0.0)
        dialog = Gtk.FileDialog(title="Select files to share")
        dialog.open_multiple(win, None, on_done)

    app = Gtk.Application(flags=Gio.ApplicationFlags.NON_UNIQUE)
    app.connect("activate", on_activate)
    GLib.idle_add(lambda: (app.activate(), False)[1])
    app.register(None)
    loop.run()
    return result


def open_inbox(path: str) -> dict:
    if not path:
        return {"ok": False, "error": "Inbox path is empty."}
    try:
        os.makedirs(path, exist_ok=True)
        subprocess.Popen(
            ["/usr/bin/xdg-open", path],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return {"ok": True}
    except OSError as err:
        return {"ok": False, "error": str(err)}


def main(argv: list[str]) -> int:
    action = argv[0] if argv else "status"
    if action == "status":
        out = run_yu_share(["status"], timeout=12.0)
    elif action == "open":
        seconds = argv[1] if len(argv) > 1 else "300"
        receive = len(argv) > 2 and argv[2] in ("1", "true", "receive")
        allow_disrupt = len(argv) > 3 and argv[3] in ("1", "true")
        cmd = ["receive" if receive else "open", "--seconds", seconds]
        if allow_disrupt:
            cmd.append("--allow-wifi-disruption")
        out = run_yu_share(cmd, timeout=75.0)
    elif action == "stop":
        out = run_yu_share(["stop"], timeout=30.0)
    elif action == "browse":
        out = run_yu_share(["browse"], timeout=45.0)
    elif action == "send":
        if len(argv) < 3:
            out = {"ok": False, "error": "Select a device and at least one file."}
        else:
            out = run_yu_share(["send", argv[1], *argv[2:18]], timeout=75.0)
    elif action in ("accept", "decline", "cancel"):
        if len(argv) < 2:
            out = {"ok": False, "error": f"Missing identifier for {action}."}
        else:
            out = run_yu_share([action, argv[1]], timeout=45.0)
    elif action == "pick-files":
        out = pick_files()
    elif action == "open-inbox":
        out = open_inbox(argv[1] if len(argv) > 1 else "")
    else:
        out = {"ok": False, "error": f"Unknown nearby action: {action}"}

    print(json.dumps(out), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
