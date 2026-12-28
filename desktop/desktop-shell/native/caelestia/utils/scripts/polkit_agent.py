#!/usr/bin/python3
"""Bridge Polkit authentication requests to the Yu OS desktop shell."""

from collections import deque
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import signal
import sys

import gi

gi.require_version("Polkit", "1.0")
gi.require_version("PolkitAgent", "1.0")
from gi.repository import Gio, GLib, Polkit, PolkitAgent

AGENT_PATH = "/org/yuos/PolicyKit1/AuthenticationAgent"
INTERFACE_XML = """
<node>
  <interface name="org.freedesktop.PolicyKit1.AuthenticationAgent">
    <method name="BeginAuthentication">
      <arg type="s" name="action_id" direction="in"/>
      <arg type="s" name="message" direction="in"/>
      <arg type="s" name="icon_name" direction="in"/>
      <arg type="a{ss}" name="details" direction="in"/>
      <arg type="s" name="cookie" direction="in"/>
      <arg type="a(sa{sv})" name="identities" direction="in"/>
    </method>
    <method name="CancelAuthentication">
      <arg type="s" name="cookie" direction="in"/>
    </method>
  </interface>
</node>
"""

# PolkitPrompt.qml translates every fixed string here through its `messages` table,
# so subtitles keep their names apart as %1, %2, … arguments.
KNOWN_PACKAGES = {
    "yuos-core": "Yu OS",
    "yuos-base": "Yu OS Base",
    "yuos-desktop": "Yu Desktop",
    "yuos-desktop-ubuntu": "Yu Desktop",
    "files": "Files",
    "settings": "Settings",
    "store": "App Store",
    "term": "Terminal",
    "terminal": "Terminal",
    "edit": "Text Editor",
    "editor": "Text Editor",
    "player": "Media Player",
    "media-player": "Media Player",
    "mail": "Mail",
    "calendar": "Calendar",
    "office": "Office",
    "browser": "Helium",
    "helium": "Helium",
    "launcher": "Launcher",
    "launchpad": "Launchpad",
    "screenshot": "Screenshots",
    "capture": "Screenshots",
    "workspace": "Workspace",
}

CALLER_APPS = {
    "yuos-store": ("App Store", "store"),
    "yuos-settings": ("System Settings", "settings"),
    "yuos-files": ("Files", "files"),
    "yuos-term": ("Terminal", "terminal"),
}


def emit(payload: dict) -> None:
    try:
        sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    except BrokenPipeError:
        os._exit(0)


def human_package_name(raw_pkg: str) -> str:
    pkg = raw_pkg.split("=", 1)[0].split(":", 1)[0].strip()
    if pkg.endswith(".deb"):
        pkg = Path(pkg).name.split("_", 1)[0]
    if pkg in KNOWN_PACKAGES:
        return KNOWN_PACKAGES[pkg]
    for prefix in ("yuos-app-", "yuos-apps-", "yuos-"):
        if pkg.startswith(prefix):
            slug = pkg[len(prefix):]
            return KNOWN_PACKAGES.get(slug, slug.replace("-", " ").title())
    return pkg


def caller_app(details: dict) -> tuple[str, str] | None:
    for key in ("polkit.subject-pid", "polkit.caller-pid"):
        raw = details.get(key, "").strip()
        if not raw.isdigit():
            continue
        pid = int(raw)
        seen = set()
        while pid > 1 and pid not in seen and len(seen) < 12:
            seen.add(pid)
            try:
                comm = Path(f"/proc/{pid}/comm").read_text().strip().lower()
                if comm in CALLER_APPS:
                    return CALLER_APPS[comm]
                stat = Path(f"/proc/{pid}/stat").read_text()
                ppid = int(stat.rsplit(")", 1)[1].split()[1])
                pid = ppid
            except (OSError, ValueError, IndexError):
                break
    return None


def full_cmdline_from_proc(details: dict) -> str:
    for key in ("polkit.subject-pid", "polkit.caller-pid"):
        raw = details.get(key, "").strip()
        if not raw.isdigit():
            continue
        try:
            data = Path(f"/proc/{int(raw)}/cmdline").read_bytes()
            parts = [p.decode("utf-8", errors="replace") for p in data.split(b"\0") if p]
            if parts and Path(parts[0]).name == "pkexec":
                idx = 1
                while idx < len(parts) and parts[idx].startswith("-"):
                    if parts[idx] in {"--user", "-u"}:
                        idx += 2
                    else:
                        idx += 1
                if idx < len(parts):
                    return shlex.join(parts[idx:])
        except OSError:
            continue
    return ""


def parse_apt_command(tokens: list[str]) -> tuple[str, str, list[str], str, str] | None:
    subcmd = None
    pkg_args: list[str] = []
    skip_next = False
    known_subcmds = {
        "update", "upgrade", "dist-upgrade", "full-upgrade",
        "install", "reinstall", "remove", "purge", "autoremove",
    }
    for tok in tokens[1:]:
        if skip_next:
            skip_next = False
            continue
        if tok in {"-o", "-c", "-t"}:
            skip_next = True
            continue
        if tok.startswith("-") or tok == "...":
            continue
        if tok in known_subcmds and subcmd is None:
            subcmd = tok
            continue
        if "=" in tok or tok.endswith(".deb") or tok.startswith("yuos-") or subcmd is not None:
            if subcmd is None and (tok in {"ll", "tall", "stall"}):
                subcmd = "install"
                continue
            pkg_args.append(tok)

    if subcmd is None and pkg_args:
        subcmd = "install"

    if subcmd in {"update", "upgrade", "dist-upgrade", "full-upgrade"}:
        return (
            "Software Update",
            "%1 wants to install system updates.",
            ["Software Update"],
            "Update",
            "store",
        )
    if subcmd not in {"install", "reinstall", "remove", "purge", "autoremove"}:
        return None

    is_remove = subcmd in {"remove", "purge", "autoremove"}
    is_reinstall = (
        subcmd == "reinstall"
        or "--reinstall" in tokens
        or any("=" in p for p in pkg_args)
    )
    names = [human_package_name(p) for p in pkg_args if not p.startswith("-") and p != "..."]
    is_os = any(
        p.split("=", 1)[0] in {"yuos-core", "yuos-base", "yuos-desktop", "yuos-desktop-ubuntu"}
        for p in pkg_args
    )
    actor = "Software Update" if is_os else "App Store"
    verb = "Remove" if is_remove else ("Update" if is_reinstall or is_os else "Install")
    action_word = verb.lower()

    if not names:
        return (actor, f"%1 wants to {action_word} software packages.", [actor], verb, "store")
    if len(names) == 1:
        return (actor, f"%1 wants to {action_word} “%2”.", [actor, names[0]], verb, "store")
    return (
        actor,
        f"%1 wants to {action_word} “%2” and %3 more.",
        [actor, names[0], str(len(names) - 1)],
        verb,
        "store",
    )


def describe_request(action_id: str, message: str, icon_name: str, details: dict) -> dict:
    cmdline = (
        full_cmdline_from_proc(details)
        or details.get("command_line")
        or details.get("polkit.exec.command_line")
        or ""
    ).strip()
    if not cmdline and action_id == "org.freedesktop.policykit.exec":
        match = re.search(r"`([^']+)'", message)
        if match:
            cmdline = match.group(1).strip()
    if not cmdline:
        cmdline = (details.get("program") or details.get("polkit.exec.path") or "").strip()

    try:
        tokens = shlex.split(cmdline) if cmdline else []
    except ValueError:
        tokens = cmdline.split()
    prog = Path(tokens[0]).name if tokens else ""

    if prog in {"apt-get", "apt", "dpkg"}:
        parsed = parse_apt_command(tokens)
        if parsed:
            title, subtitle, args, verb, kind = parsed
            return {"title": title, "subtitle": subtitle, "subtitleArgs": args, "actionVerb": verb, "iconKind": kind, "iconName": ""}

    if prog in {"yuos-approval-helper", "yuos-admin-approval-helper"}:
        return {
            "title": "Privacy & Security",
            "subtitle": "Yu OS wants to apply your permission changes.",
            "actionVerb": "Allow",
            "iconKind": "settings",
            "iconName": "",
        }

    if prog == "yuos-setup-update" or action_id.startswith(
        ("org.yuos.setup-update", "org.freedesktop.packagekit.system-update")
    ):
        return {
            "title": "Software Update",
            "subtitle": "%1 wants to update this system.",
            "subtitleArgs": ["Software Update"],
            "actionVerb": "Update",
            "iconKind": "store",
            "iconName": "",
        }

    if action_id == "org.freedesktop.policykit.exec":
        caller = caller_app(details)
        title, kind = caller if caller else ("Terminal", "terminal")
        target = prog or "a command"
        return {
            "title": title,
            "subtitle": "%1 wants to run “%2” with administrator privileges.",
            "subtitleArgs": [title, target],
            "actionVerb": "Allow",
            "iconKind": kind,
            "iconName": icon_name or "",
        }

    cleaned = re.sub(
        r"^Authentication is (?:required|needed) to\s+",
        "",
        message.strip(),
        flags=re.IGNORECASE,
    )
    cleaned = re.sub(r"`([^']+)'", r"“\1”", cleaned)
    if cleaned:
        cleaned = cleaned[0].upper() + cleaned[1:]
        if cleaned[-1].isascii() and not cleaned.endswith((".", "!", "?")):
            cleaned += "."
    else:
        cleaned = "Administrator authentication is required to make changes."

    if any(k in action_id for k in ("packagekit", "flatpak", "apt", "yuos.desktop.software")):
        return {"title": "App Store", "subtitle": cleaned, "actionVerb": "Unlock", "iconKind": "store", "iconName": icon_name}
    if action_id == "org.yuos.desktop.confirm-owner":
        # yuos-system-settings puts the App's id, its name and what it is for in these two.
        name, _, reason = message.partition("\n")
        return {"title": name, "subtitle": " ".join(reason.split()), "actionVerb": "OK", "app": icon_name}
    return {
        "title": "System Settings",
        "subtitle": cleaned,
        "actionVerb": "Unlock",
        "iconKind": "settings",
        "iconName": icon_name or "",
    }


def resolve_users(identities: list) -> list[dict]:
    users = []
    seen = set()
    for kind, props in identities:
        if kind != "unix-user" or "uid" not in props:
            continue
        uid = int(props["uid"])
        if uid in seen:
            continue
        seen.add(uid)
        try:
            pw = pwd.getpwuid(uid)
            gecos = (pw.pw_gecos or "").split(",", 1)[0].strip()
            users.append({"uid": uid, "name": pw.pw_name, "display": gecos or pw.pw_name})
        except KeyError:
            users.append({"uid": uid, "name": str(uid), "display": f"User {uid}"})
    return users


class AgentDaemon:
    def __init__(self, loop: GLib.MainLoop) -> None:
        self.loop = loop
        self.bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        self.node_info = Gio.DBusNodeInfo.new_for_xml(INTERFACE_XML).interfaces[0]
        self.reg_id = 0
        self.registered = False
        self.subject_variant = None
        self.queue: deque[dict] = deque()
        self.active: dict | None = None
        self.session: PolkitAgent.Session | None = None

    def start(self) -> None:
        session = Polkit.UnixSession.new_for_process_sync(os.getpid(), None)
        self.subject_variant = (
            "unix-session",
            {"session-id": GLib.Variant("s", session.get_session_id())},
        )
        self.reg_id = self.bus.register_object(
            AGENT_PATH, self.node_info, self._on_method_call, None, None
        )
        locale = os.environ.get("LANG") or "en_US.UTF-8"
        self.bus.call_sync(
            "org.freedesktop.PolicyKit1",
            "/org/freedesktop/PolicyKit1/Authority",
            "org.freedesktop.PolicyKit1.Authority",
            "RegisterAuthenticationAgent",
            GLib.Variant("((sa{sv})ss)", (self.subject_variant, locale, AGENT_PATH)),
            None,
            Gio.DBusCallFlags.NONE,
            -1,
            None,
        )
        self.registered = True
        emit({"active": False})

    def shutdown(self) -> None:
        if self.session is not None:
            try:
                self.session.cancel()
            except Exception:
                pass
            self.session = None
        if self.active is not None:
            self._fail_cancelled(self.active["invocation"])
            self.active = None
        while self.queue:
            req = self.queue.popleft()
            self._fail_cancelled(req["invocation"])
        if self.registered and self.subject_variant is not None:
            try:
                self.bus.call_sync(
                    "org.freedesktop.PolicyKit1",
                    "/org/freedesktop/PolicyKit1/Authority",
                    "org.freedesktop.PolicyKit1.Authority",
                    "UnregisterAuthenticationAgent",
                    GLib.Variant("((sa{sv})s)", (self.subject_variant, AGENT_PATH)),
                    None,
                    Gio.DBusCallFlags.NONE,
                    1000,
                    None,
                )
            except Exception:
                pass
            self.registered = False
        if self.reg_id:
            self.bus.unregister_object(self.reg_id)
            self.reg_id = 0

    @staticmethod
    def _fail_cancelled(invocation: Gio.DBusMethodInvocation) -> None:
        try:
            invocation.return_dbus_error(
                "org.freedesktop.PolicyKit1.Error.Cancelled",
                "Authentication request was dismissed by the user.",
            )
        except Exception:
            pass

    def _on_method_call(self, _conn, _sender, _path, _iface, method: str, params: GLib.Variant, invocation: Gio.DBusMethodInvocation) -> None:
        if method == "BeginAuthentication":
            action_id, message, icon_name, details, cookie, identities = params.unpack()
            users = resolve_users(identities)
            if not users:
                invocation.return_dbus_error(
                    "org.freedesktop.PolicyKit1.Error.Failed",
                    "No valid unix-user identities available for authentication.",
                )
                return
            own_uid = os.getuid()
            default_uid = own_uid if any(u["uid"] == own_uid for u in users) else users[0]["uid"]
            meta = describe_request(action_id, message, icon_name, details)
            req = {
                "invocation": invocation,
                "cookie": cookie,
                "users": users,
                "showUser": len(users) > 1 or default_uid != own_uid,
                "selectedUid": default_uid,
                "prompt": "Password",
                "echo": False,
                "waiting": True,
                "error": "",
                "failedCount": 0,
                "cancelled": False,
                **meta,
            }
            self.queue.append(req)
            if self.active is None:
                self._activate_next()
        elif method == "CancelAuthentication":
            (cookie,) = params.unpack()
            invocation.return_value(None)
            if self.active and self.active["cookie"] == cookie:
                self._cancel_active()
            else:
                kept = deque()
                while self.queue:
                    item = self.queue.popleft()
                    if item["cookie"] == cookie:
                        self._fail_cancelled(item["invocation"])
                    else:
                        kept.append(item)
                self.queue = kept

    def _publish_active(self) -> None:
        if not self.active:
            emit({"active": False})
            return
        payload = {k: v for k, v in self.active.items() if k not in {"invocation", "cancelled"}}
        payload["active"] = True
        emit(payload)

    def _activate_next(self) -> None:
        if not self.queue:
            self.active = None
            emit({"active": False})
            return
        self.active = self.queue.popleft()
        self._start_pam_session()

    def _start_pam_session(self) -> None:
        if not self.active:
            return
        if self.session is not None:
            try:
                self.session.cancel()
            except Exception:
                pass
            self.session = None
        identity = Polkit.UnixUser.new(self.active["selectedUid"])
        session = PolkitAgent.Session.new(identity, self.active["cookie"])
        session.connect("request", self._on_pam_request)
        session.connect("show-error", self._on_pam_error)
        session.connect("show-info", self._on_pam_info)
        session.connect("completed", self._on_pam_completed)
        self.session = session
        self.active["waiting"] = True
        self._publish_active()
        session.initiate()

    def _on_pam_request(self, session: PolkitAgent.Session, prompt: str, echo: bool) -> None:
        if session is not self.session or not self.active:
            return
        clean_prompt = re.sub(r"[\s:]+$", "", (prompt or "").strip()) or "Password"
        self.active["prompt"] = clean_prompt
        self.active["echo"] = bool(echo)
        self.active["waiting"] = False
        self._publish_active()

    def _on_pam_error(self, session: PolkitAgent.Session, msg: str) -> None:
        if session is not self.session or not self.active:
            return
        text = (msg or "").strip()
        if text:
            self.active["error"] = text
            self._publish_active()

    def _on_pam_info(self, session: PolkitAgent.Session, msg: str) -> None:
        if session is not self.session or not self.active:
            return

    def _on_pam_completed(self, session: PolkitAgent.Session, gained: bool) -> None:
        if session is not self.session or not self.active:
            return
        self.session = None
        req = self.active
        if gained:
            self.active = None
            req["invocation"].return_value(None)
            if req.get("app"):
                emit({"confirmed": req["app"]})
            self._activate_next()
            return
        if req["cancelled"]:
            self.active = None
            self._fail_cancelled(req["invocation"])
            self._activate_next()
            return
        req["failedCount"] += 1
        if not req["error"]:
            req["error"] = "Incorrect password."
        self._start_pam_session()

    def _cancel_active(self) -> None:
        if not self.active:
            return
        self.active["cancelled"] = True
        if self.session is not None:
            self.session.cancel()
        else:
            req = self.active
            self.active = None
            self._fail_cancelled(req["invocation"])
            self._activate_next()

    def handle_stdin_command(self, line: str) -> None:
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            return
        cmd = msg.get("cmd")
        if cmd == "submit" and self.active and self.session and not self.active["waiting"]:
            self.active["waiting"] = True
            self.active["error"] = ""
            self._publish_active()
            self.session.response(str(msg.get("response", "")))
        elif cmd == "cancel":
            self._cancel_active()
        elif cmd == "select_user" and self.active:
            uid = int(msg.get("uid", -1))
            if uid != self.active["selectedUid"] and any(u["uid"] == uid for u in self.active["users"]):
                self.active["selectedUid"] = uid
                self.active["error"] = ""
                self._start_pam_session()


def main() -> None:
    loop = GLib.MainLoop()
    daemon = AgentDaemon(loop)
    daemon.start()

    def stop(*_args) -> bool:
        loop.quit()
        return GLib.SOURCE_REMOVE

    def on_stdin(_fd: int, cond: GLib.IOCondition) -> bool:
        if cond & (GLib.IOCondition.HUP | GLib.IOCondition.ERR):
            loop.quit()
            return False
        line = sys.stdin.readline()
        if not line:
            loop.quit()
            return False
        daemon.handle_stdin_command(line)
        return True

    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, stop)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, stop)
    GLib.io_add_watch(sys.stdin.fileno(), GLib.IOCondition.IN | GLib.IOCondition.HUP | GLib.IOCondition.ERR, on_stdin)

    try:
        loop.run()
    finally:
        daemon.shutdown()


if __name__ == "__main__":
    main()
