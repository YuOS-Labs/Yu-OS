"""Check required desktop drivers from /var/lib/yuos/driver-setup/status.json."""

import json
import os
from pathlib import Path
import subprocess


ROOT = Path("/var/lib/yuos-updates")
STATUS = ROOT / "setup.json"
COMPLETED = ROOT / "setup-complete"
RESUME = ROOT / f"resume-{os.getuid()}"
DRIVER_DIR = Path("/var/lib/yuos/driver-setup")
DRIVER_STATUS = DRIVER_DIR / "status.json"
DRIVER_RUNNING = Path("/run/yuos-driver-online")
DRIVER_UNIT = "yuos-driver-online.service"
REQUEST = ("/usr/bin/pkexec", "--disable-internal-agent", "/usr/libexec/yuos-setup-update")


class Updates:
    def __init__(self, Gio, GLib, send):
        self.Gio, self.GLib, self.send = Gio, GLib, send
        self.selected = False
        self.online = False
        self.view = ("ready", False)
        self.snapshot = None
        self.child = None
        self.watchdog = 0
        self.install_timer = 0
        self.timed_out = False

    def service_active(self):
        if DRIVER_RUNNING.is_dir():
            return True
        try:
            out = subprocess.run(
                ["/usr/bin/systemctl", "show", DRIVER_UNIT, "-p", "ActiveState"],
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                text=True, timeout=3, check=True,
            ).stdout.splitlines()
        except (OSError, subprocess.SubprocessError):
            return False
        return any(line in {"ActiveState=active", "ActiveState=activating"} for line in out)

    def read(self):
        try:
            value = json.loads(DRIVER_STATUS.read_text())
        except (OSError, ValueError, TypeError):
            return "ready", False
        if not isinstance(value, dict):
            return "ready", False
        state = value.get("state")
        required = value.get("desktop_required") is True
        if not required or state == "ready":
            return "ready", False
        if state == "installing" or self.service_active():
            return ("required-failed" if self.timed_out else "installing"), True
        if state == "failed":
            return "required-failed", True
        return ("required-failed" if self.online and self.timed_out else "required-offline"), True

    def driver_required(self):
        _, required = self.read()
        return required

    def check(self):
        self.poll()
        if self.view[1]:
            self.enter()

    def poll(self):
        self.view = self.read()
        drivers, required = self.view
        if drivers != "installing" and self.install_timer:
            self.GLib.source_remove(self.install_timer)
            self.install_timer = 0
        snapshot = (drivers, required)
        if self.snapshot != snapshot:
            self.snapshot = snapshot
            self.send(driverPhase=drivers, driverRequired=required, softwarePhase="current", updateError="")
        return self.GLib.SOURCE_CONTINUE if self.selected or required else self.GLib.SOURCE_REMOVE

    def enter(self):
        if self.selected:
            return
        self.selected = True
        self.poll()
        self.GLib.timeout_add(500, self.poll)
        if self.view[1] and self.online:
            self.start()

    def connectivity(self, online):
        reconnected = online and not self.online
        self.online = online
        if reconnected and self.view[1]:
            self.start()

    def start(self):
        if not self.driver_required() or self.child is not None:
            return
        self.timed_out = False
        self.send(updateError="", updateRequest=True)
        if self.install_timer:
            self.GLib.source_remove(self.install_timer)

        def on_install_timeout():
            self.install_timer = 0
            self.timed_out = True
            self.poll()
            self.send(updateRequest=False, updateError="timeout")
            return self.GLib.SOURCE_REMOVE

        self.install_timer = self.GLib.timeout_add_seconds(60, on_install_timeout)

        def started(success):
            self.poll()
            self.send(updateRequest=False, updateError="" if success else "unavailable")

        self.request("start", started)

    def allows(self, restart=False):
        if restart:
            return False
        return not self.driver_required()

    def request(self, action, settled):
        if self.child is not None:
            settled(False)
            return
        try:
            flags = self.Gio.SubprocessFlags
            launcher = self.Gio.SubprocessLauncher.new(flags.NONE)
            launcher.unsetenv("SHELL")
            self.child = launcher.spawnv([*REQUEST, action])
        except self.GLib.Error:
            settled(False)
            return

        child = self.child

        def kill_child():
            self.watchdog = 0
            child.force_exit()
            return self.GLib.SOURCE_REMOVE

        self.watchdog = self.GLib.timeout_add_seconds(10, kill_child)

        def received(proc, result):
            if self.watchdog:
                self.GLib.source_remove(self.watchdog)
                self.watchdog = 0
            self.child = None
            try:
                success = proc.wait_check_finish(result)
            except self.GLib.Error:
                success = False
            settled(success)

        child.wait_check_async(None, received)
