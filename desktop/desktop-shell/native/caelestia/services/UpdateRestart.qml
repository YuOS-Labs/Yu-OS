pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n

// Tracks whether Yu OS updates wait for a restart, and the restart logind has scheduled.
Singleton {
    id: root

    // "install" when a prepared update installs at the next restart, "finish" when
    // installed updates take effect then, "" when nothing waits for a restart.
    property string pending: ""
    property int estimateMinutes: 1
    // In ms since the epoch; 0 when none.
    property real scheduledAt: 0
    property real snoozedUntil: 0
    property real now: Date.now()

    readonly property bool isZh: `${Qt.locale().name || Quickshell.env("LANG") || ""}`.toLowerCase().startsWith("zh")
    readonly property bool reminding: scheduledAt > 0 && scheduledAt - now <= 15 * 60000
    readonly property bool shown: pending !== "" && now >= snoozedUntil && (scheduledAt === 0 || reminding)

    // Asks again in an hour, and calls off a restart that is about to happen.
    function snooze(): void {
        snoozedUntil = Date.now() + 3600000;
        if (scheduledAt > 0)
            schedule(0);
    }

    function schedule(time: real): void {
        if (scheduler.running)
            return;
        scheduler.time = time;
        scheduler.command = ["/usr/bin/systemctl", "reboot", "--no-wall",
            `--when=${time > 0 ? Qt.formatDateTime(new Date(time), "yyyy-MM-dd HH:mm:ss") : "cancel"}`];
        scheduler.running = true;
    }

    function parse(text: string): void {
        const values = {};
        for (const line of text.split("\n")) {
            const at = line.indexOf("=");
            if (at > 0)
                values[line.slice(0, at)] = line.slice(at + 1).trim();
        }

        // systemd-analyze prints the last boot as e.g. "21.517s" or "1min 5.1s".
        const boot = /(?:(\d+)min\s*)?([\d.]+)s/.exec(values.boot ?? "");
        let seconds = boot ? Number(boot[1] ?? 0) * 60 + Number(boot[2]) : 60;
        // The last APT transaction that upgraded Yu OS, for installs that run at restart.
        const install = (values.install ?? "").split(" ").map(t => Date.parse(t));
        if (values.pending === "install" && install.length === 2 && install[1] > install[0])
            seconds += (install[1] - install[0]) / 1000;
        estimateMinutes = Math.max(1, Math.ceil(seconds / 60));

        // busctl prints (st): "reboot" <µs since the epoch>, or an empty type when none.
        const scheduled = /"reboot" (\d+)/.exec(values.scheduled ?? "");
        scheduledAt = scheduled ? Number(scheduled[1]) / 1000 : 0;
        pending = values.pending ?? "";
    }

    Process {
        id: scan

        command: ["/bin/sh", "-c", `
            if [ "$(readlink /system-update 2>/dev/null)" = /var/lib/yuos-updates ]; then
                echo pending=install
            elif [ -e /run/reboot-required ] || find /proc/[0-9]*/exe -maxdepth 0 -user "$(id -u)" -lname '* (deleted)' -printf '%l\\n' 2>/dev/null \\
                    | grep -E '^/usr/(local/bin|lib/yuos)/' | grep -qv '^/usr/lib/yuos/apps/'; then
                echo pending=finish
            fi
            echo "boot=$(systemd-analyze 2>/dev/null | sed -n '1s/.*= //p')"
            awk '/^Start-Date/{s=$2"T"$3} /^End-Date/{e=$2"T"$3} /yuos-core:/{u=1} /^$/{if(u)l=s" "e; u=0} END{if(u)l=s" "e; print "install="l}' /var/log/apt/history.log 2>/dev/null
            echo "scheduled=$(busctl --system get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager ScheduledShutdown 2>/dev/null)"
        `]
        stdout: StdioCollector {
            onStreamFinished: root.parse(text)
        }
    }

    Process {
        id: scheduler

        property real time: 0

        onExited: exitCode => {
            if (exitCode === 0)
                root.scheduledAt = time;
            else
                Toaster.toast(root.isZh ? "未能安排重启" : Tr.tr("Restart not scheduled"),
                    root.isZh ? "系统没有确认这次安排。" : Tr.tr("The OS did not confirm the scheduled restart."), "error");
        }
    }

    Timer {
        interval: 60000
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: {
            root.now = Date.now();
            scan.running = true;
        }
    }
}
