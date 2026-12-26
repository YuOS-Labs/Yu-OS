"""Execute desktop menu and power actions directly in the user's Wayland session."""

import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys

APPS_ROOT = Path("/usr/lib/yuos/apps")
PUBLISHERS = Path("/usr/lib/yuos/trust/publishers.d")
APP_LAUNCH_HELPER = Path("/usr/libexec/yuos-app-launch")
SHELL_PRIVATE_ENV_KEYS = (
    "YUOS_APP_ID",
    "YUOS_APP_GUI",
    "YUOS_APP_OPTIONAL_NEEDS_UNGRANTED_JSON",
    "YUOS_APP_RESOURCE_DIR",
    "YUOS_ARGS_JSON",
    "YUOS_COMMAND",
    "YUOS_CREDENTIALS_DIR",
    "YUOS_DATA_DIR",
    "YUOS_OWNER_HOME",
    "YUOS_PERMS_MODE",
    "YUOS_SESSION",
    "YUOS_USER_CONFIG_DIR",
    "APPIMAGE",
    "APPDIR",
    "ARGV0",
    "OWNING_APPIMAGE",
)
DESKTOP_ID_MAP = {
    "com.yuos.Term": "yuos-term",
    "com.yuos.Settings": "yuos-settings",
    "com.yuos.Files": "yuos-files",
    "com.yuos.Store": "yuos-store",
    "com.yuos.Edit": "yuos-edit",
    "com.yuos.Player": "yuos-player",
    "com.yuos.MediaPlayer": "yuos-player",
    "com.yuos.Screenshot": "yuos-screenshot",
    "com.yuos.Screenshots": "yuos-screenshot",
    "com.yuos.Launcher": "yuos-launcher",
    "com.yuos.Notifications": "yuos-notifications",
    "com.yuos.Browser": "yuos-browser",
    "com.yuos.Workspace": "workspace",
    "com.yuos.Monitor": "yuos-monitor",
}
SINGLE_INSTANCE_APPS = {"yuos-settings", "yuos-launcher", "yuos-monitor"}


def emit(**fields) -> None:
    print(json.dumps(fields), flush=True)


def clean_app_env() -> dict[str, str]:
    env = os.environ.copy()
    for key in SHELL_PRIVATE_ENV_KEYS:
        env.pop(key, None)
    return env


def wrap_app_launch(argv: list[str]) -> list[str]:
    if APP_LAUNCH_HELPER.is_file():
        return [str(APP_LAUNCH_HELPER), "--", *argv]
    if Path("/usr/bin/choom").is_file():
        return ["/usr/bin/choom", "-n", "200", "--", *argv]
    return argv


def focus_existing_window(selection: str, app_id: str | None, extra: list[str] | None = None) -> bool:
    candidates = {selection.lower(), selection.removesuffix(".desktop").lower()}
    if app_id:
        candidates.add(app_id.lower())
    for item in extra or ():
        if item:
            candidates.add(item.lower())
    try:
        proc = subprocess.run(
            ["/usr/bin/hyprctl", "-j", "clients"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=2,
            check=False,
        )
        if proc.returncode != 0:
            return False
        for client in json.loads(proc.stdout):
            cls = str(client.get("class") or "").lower()
            init_cls = str(client.get("initialClass") or "").lower()
            if cls in candidates or init_cls in candidates or any(
                cls.startswith(c + ".") for c in candidates if c
            ):
                addr = client.get("address")
                if addr:
                    subprocess.run(
                        [
                            "/usr/bin/hyprctl",
                            "eval",
                            f"local w = hl.get_window('address:{addr}'); if w then hl.dispatch(hl.dsp.focus({{ window = w }})); hl.dispatch(hl.dsp.window.alter_zorder({{ mode = 'top', window = w }})) end",
                        ],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                        timeout=2,
                        check=False,
                    )
                    return True
    except Exception:
        pass
    return False


def desktop_wm_class(selection: str, home: Path) -> str | None:
    clean = selection.removesuffix(".desktop")
    dirs = [
        home / ".local/share/applications",
        Path("/usr/local/share/applications"),
        Path("/usr/share/applications"),
    ]
    for d in dirs:
        path = d / f"{clean}.desktop"
        if not path.is_file():
            continue
        try:
            for line in path.read_text(encoding="utf-8", errors="ignore").splitlines():
                if line.startswith("StartupWMClass="):
                    val = line.split("=", 1)[1].strip()
                    if val:
                        return val
        except OSError:
            pass
    return None


def resolve_app_dir(selection: str) -> Path | None:
    clean = selection.removesuffix(".desktop")
    mapped = DESKTOP_ID_MAP.get(clean, clean)
    direct = APPS_ROOT / mapped
    try:
        if (direct / "app.json").is_file():
            return direct
    except OSError:
        pass
    try:
        if APPS_ROOT.is_dir():
            for app_dir in sorted(APPS_ROOT.iterdir()):
                try:
                    desktop_file = app_dir / "resources/usr/share/applications" / f"{clean}.desktop"
                    if desktop_file.is_file() and (app_dir / "app.json").is_file():
                        return app_dir
                except OSError:
                    continue
    except OSError:
        pass
    return None


def take_pending_browser_url(home: Path) -> str | None:
    base = home / ".local/share/yuos/apps/desktop-shell"
    for candidate in (
        base / "pending-browser-url.txt",
        base / "desktop-shell/pending-browser-url.txt",
    ):
        try:
            raw = candidate.read_text(encoding="utf-8")
            candidate.unlink(missing_ok=True)
            trimmed = raw.strip()
            if trimmed.startswith("https://github.com/YuOS-Labs/Yu-OS/issues/new?"):
                return trimmed
        except OSError:
            pass
    return None


def launch_browser(home: Path, new_window: bool = False) -> bool:
    for candidate in (
        "/usr/lib/yuos/apps/yuos-browser/bin/yuos-browser",
        "/opt/helium/helium",
        "/usr/bin/helium",
    ):
        if Path(candidate).is_file():
            argv = [candidate]
            if candidate.endswith("yuos-browser"):
                argv.append("--gui")
            ext = Path("/usr/share/yuos/extensions/yuos-agent-browser")
            if (ext / "manifest.json").is_file():
                argv.append(f"--load-extension={ext}")
            url = take_pending_browser_url(home)
            if new_window and not url and not candidate.endswith("yuos-browser"):
                argv.append("--new-window")
            if url:
                argv.append(url)
            subprocess.Popen(
                wrap_app_launch(argv),
                cwd=str(home),
                env=clean_app_env(),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            return True
    return False


def launch_desktop_new_window(selection: str, home: Path) -> bool:
    clean = selection.removesuffix(".desktop")
    dirs = [
        home / ".local/share/applications",
        Path("/usr/local/share/applications"),
        Path("/usr/share/applications"),
    ]
    desktop_file = next(
        (d / f"{clean}.desktop" for d in dirs if (d / f"{clean}.desktop").is_file()),
        None,
    )
    if desktop_file is None:
        return False
    section = ""
    exec_line = None
    try:
        for raw in desktop_file.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = raw.strip()
            if line.startswith("[") and line.endswith("]"):
                section = line[1:-1]
            elif section.lower() in (
                "desktop action new-window",
                "desktop action new-empty-window",
            ) and line.startswith("Exec="):
                exec_line = line[5:].strip()
                break
    except OSError:
        return False
    if not exec_line:
        return False
    argv = [
        tok
        for tok in shlex.split(exec_line)
        if tok not in ("%u", "%U", "%f", "%F", "%i", "%c", "%k")
    ]
    if not argv:
        return False
    try:
        subprocess.Popen(
            wrap_app_launch(argv),
            cwd=str(home),
            env=clean_app_env(),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return True
    except OSError:
        return False


def signed_by_yu_os(app_dir: Path) -> bool:
    try:
        envelope = json.loads((app_dir / ".provenance.json").read_text(encoding="utf-8"))
        return any(
            key["key_id"] == envelope["signature"]["key_id"] and key["status"] == "active"
            for path in PUBLISHERS.glob("*.json")
            for key in json.loads(path.read_text(encoding="utf-8"))["keys"]
        )
    except (OSError, ValueError, KeyError, TypeError):
        return False


def damaged(app_dir: Path) -> bool:
    """Whether an App no longer matches its signature. `yu` then tells the owner."""
    proc = subprocess.run(
        ["/usr/local/bin/yu", "__app-damaged", app_dir.name],
        stdout=subprocess.PIPE,
        text=True,
        check=False,
        timeout=10,
    )
    return proc.returncode == 0 and json.loads(proc.stdout)["damaged"]


def open_in_sandbox(kind: str, selection: str) -> bool:
    """Apps that Yu OS did not sign start in their sandbox, which the desktop sets up."""
    action = "activate" if kind == "activate" else "run"
    proc = subprocess.run(
        ["/usr/local/bin/yu", "__desktop-menu", action, selection.removesuffix(".desktop")],
        stdout=subprocess.DEVNULL,
        check=False,
        timeout=10,
    )
    return proc.returncode == 0


def launch_yuos_app(app_dir: Path, kind: str, selection: str, home: Path) -> bool:
    manifest = json.loads((app_dir / "app.json").read_text(encoding="utf-8"))
    app_id = manifest["id"]
    desktop = manifest.get("desktop") or {}
    single_instance = bool(desktop.get("single_instance")) or app_id in SINGLE_INSTANCE_APPS
    if (kind == "activate" or single_instance) and focus_existing_window(selection, app_id):
        return True

    entry_rel = desktop.get("entry") or manifest.get("entry") or f"bin/{app_id}"
    entry_path = app_dir / entry_rel
    if not entry_path.is_file():
        alt = app_dir / "bin" / app_id
        if alt.is_file():
            entry_path = alt
        else:
            return False

    selector = desktop.get("exec") or "--gui"
    runtime = manifest.get("runtime") or "binary"
    if runtime == "python":
        argv = ["/usr/bin/python3", str(entry_path), selector]
    elif app_id == "yuos-term":
        argv = [str(entry_path)]
    else:
        argv = [str(entry_path), selector]

    app_data_dir = home / ".local/share/yuos/apps" / app_id
    app_data_dir.mkdir(parents=True, exist_ok=True)
    owner_theme = home / ".config/cosmic/com.yuos.Theme.Mode/v1/is_dark"
    if owner_theme.is_file():
        target_theme = app_data_dir / ".config/cosmic/com.yuos.Theme.Mode/v1/is_dark"
        target_theme.parent.mkdir(parents=True, exist_ok=True)
        try:
            target_theme.write_text(owner_theme.read_text(encoding="utf-8"), encoding="utf-8")
        except OSError:
            pass

    env = clean_app_env()
    uid = os.getuid()
    runtime_dir = env.get("XDG_RUNTIME_DIR") or f"/run/user/{uid}"
    env["HOME"] = str(home)
    env["PATH"] = "/usr/local/bin:/usr/bin:/bin"
    env["PYTHONPATH"] = "/usr/lib/yuos/python"
    env["YUOS_APPS_DIR"] = "/usr/lib/yuos/apps"
    env["YUOS_APP_ID"] = app_id
    env["YUOS_APP_GUI"] = "1"
    env["YUOS_PERMS_MODE"] = "permissive"
    env["YUOS_SESSION"] = f"host-{app_id}"
    env["YUOS_COMMAND"] = selector
    env["YUOS_DATA_DIR"] = str(app_data_dir)
    env["XDG_RUNTIME_DIR"] = runtime_dir
    env.setdefault("DBUS_SESSION_BUS_ADDRESS", f"unix:path={runtime_dir}/bus")
    env.setdefault("SHELL", "/bin/bash")
    env.setdefault("TERM", "xterm-256color")

    resources_dir = app_dir / "resources"
    if resources_dir.is_dir():
        env["YUOS_APP_RESOURCE_DIR"] = str(resources_dir)
        share_dir = resources_dir / "usr/share"
        if share_dir.is_dir():
            env["XDG_DATA_DIRS"] = f"{share_dir}:/usr/local/share:/usr/share"

    subprocess.Popen(
        wrap_app_launch(argv),
        cwd=str(home),
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    return True


def main(args: list[str]) -> int:
    if len(args) != 2:
        emit(error="Expected one desktop action.")
        return 2
    kind, selection = args
    if kind == "power" and selection in (
        "poweroff",
        "reboot",
        "suspend",
        "hibernate",
        "suspend-then-hibernate",
    ):
        proc = None
        if selection == "suspend":
            proc = subprocess.run(["/usr/bin/systemctl", "suspend-then-hibernate"], check=False, timeout=10, stderr=subprocess.DEVNULL)
        if proc is None or proc.returncode != 0:
            proc = subprocess.run(["/usr/bin/systemctl", selection], check=False, timeout=10)
        if proc.returncode == 0:
            emit(submitted=True)
            return 0
        emit(submitted=False)
        return 1

    if kind not in ("launch", "activate") or not re.fullmatch(
        r"[A-Za-z0-9][A-Za-z0-9 ._-]{0,254}", selection
    ):
        emit(error="Invalid desktop action.")
        return 2

    home = Path(os.environ.get("HOME") or f"/home/{os.environ.get('USER', '')}").resolve()
    clean = selection.removesuffix(".desktop")

    if clean in ("com.yuos.Agent", "yuos-agent-ui"):
        if kind == "activate" and focus_existing_window(selection, "yuos-agent-ui"):
            emit(submitted=True)
            return 0
        subprocess.Popen(
            ["/usr/local/bin/yuos-agent-ui"],
            cwd=str(home),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        emit(submitted=True)
        return 0

    if clean in ("com.yuos.Browser", "helium", "helium-browser", "yuos-browser"):
        if kind == "activate" and focus_existing_window(
            selection, "yuos-browser", ["helium", "helium-browser", "chromium"]
        ):
            emit(submitted=True)
            return 0
        if damaged(APPS_ROOT / "yuos-browser") or launch_browser(home, new_window=(kind == "launch")):
            emit(submitted=True)
            return 0

    app_dir = resolve_app_dir(selection)
    if app_dir is not None and not signed_by_yu_os(app_dir):
        submitted = open_in_sandbox(kind, selection)
        emit(submitted=submitted)
        return 0 if submitted else 1
    if app_dir is not None and damaged(app_dir):
        emit(submitted=True)
        return 0
    if app_dir is not None and launch_yuos_app(app_dir, kind, selection, home):
        emit(submitted=True)
        return 0

    if kind == "activate":
        wm_class = desktop_wm_class(selection, home)
        if focus_existing_window(selection, wm_class):
            emit(submitted=True)
            return 0

    if kind == "launch" and launch_desktop_new_window(selection, home):
        emit(submitted=True)
        return 0

    proc = subprocess.run(
        wrap_app_launch(["/usr/bin/gtk4-launch", selection]),
        env=clean_app_env(),
        check=False,
        timeout=10,
    )
    if proc.returncode == 0:
        emit(submitted=True)
        return 0

    emit(submitted=False)
    return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

