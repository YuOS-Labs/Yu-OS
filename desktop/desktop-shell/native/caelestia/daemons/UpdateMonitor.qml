pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.I18n
import qs.services

// When Yu OS updates wait for a restart, post a notification like Windows' "Restart
// required (estimate: N min)" with Snooze, Pick a time (Settings > System Updates) and
// Restart now. It asks again at every sign-in and 15 minutes before a scheduled restart.
Scope {
    id: root

    // "install" when a prepared update installs at the next restart, "finish" when
    // installed updates take effect then, "" when nothing waits for a restart.
    property string pending: ""
    property int estimateMinutes: 1
    // Restart time logind has scheduled, in ms since the epoch; 0 when none.
    property real scheduledAt: 0
    property real snoozedUntil: 0
    property NotifData entry: null

    readonly property bool isZh: `${Qt.locale().name || Quickshell.env("LANG") || ""}`.toLowerCase().startsWith("zh")

    function when(time: real): string {
        const d = new Date(time);
        const today = new Date();
        today.setHours(0, 0, 0, 0);
        const days = Math.floor((d.getTime() - today.getTime()) / 86400000);
        const day = days === 0 ? (isZh ? "今天" : Tr.tr("Today"))
            : days === 1 ? (isZh ? "明天" : Tr.tr("Tomorrow"))
            : Qt.locale().dayName(d.getDay(), Locale.LongFormat);
        return `${day} ${d.toLocaleTimeString(Qt.locale(), Locale.ShortFormat)}`;
    }

    function parse(text: string): void {
        const values = {};
        for (const line of text.split("\n")) {
            const at = line.indexOf("=");
            if (at > 0)
                values[line.slice(0, at)] = line.slice(at + 1).trim();
        }
        pending = values.pending ?? "";

        // systemd-analyze prints the last boot as e.g. "21.517s" or "1min 5.1s".
        const boot = /(?:(\d+)min\s*)?([\d.]+)s/.exec(values.boot ?? "");
        let seconds = boot ? Number(boot[1] ?? 0) * 60 + Number(boot[2]) : 60;
        // The last APT transaction that upgraded Yu OS, for installs that run at restart.
        const install = (values.install ?? "").split(" ").map(t => Date.parse(t));
        if (pending === "install" && install.length === 2 && install[1] > install[0])
            seconds += (install[1] - install[0]) / 1000;
        estimateMinutes = Math.max(1, Math.ceil(seconds / 60));

        // busctl: (st) "reboot" <µs since the epoch>, or an empty type when none.
        const scheduled = /"reboot" (\d+)/.exec(values.scheduled ?? "");
        scheduledAt = scheduled ? Number(scheduled[1]) / 1000 : 0;
        sync();
    }

    function sync(): void {
        const now = Date.now();
        const reminding = scheduledAt > 0 && scheduledAt - now <= 15 * 60000;
        if (pending === "" || now < snoozedUntil || (scheduledAt > 0 && !reminding)) {
            const shown = entry;
            entry = null;
            shown?.retire();
            return;
        }

        const estimate = isZh ? `预计 ${estimateMinutes} 分钟` : Tr.tr("Estimate: %1 min").arg(estimateMinutes);
        const summary = pending === "install"
            ? (isZh ? "重启以安装更新" : Tr.tr("Restart to install updates"))
            : (isZh ? "重启以完成更新" : Tr.tr("Restart to finish updating"));
        const body = reminding
            ? (isZh ? `将于${when(scheduledAt)} 重启` : Tr.tr("Restarts %1").arg(when(scheduledAt)))
            : estimate;
        const actions = [{
            identifier: "pick",
            text: isZh ? "选择时间" : Tr.tr("Schedule"),
            invoke: () => {
                Quickshell.execDetached(["/usr/libexec/yuos-app-launch", "--",
                    "/usr/lib/yuos/apps/yuos-settings/bin/yuos-settings", "--gui", "system-updates"]);
                root.entry?.close();
            }
        }, {
            identifier: "restart",
            text: isZh ? "立即重启" : Tr.tr("Restart"),
            invoke: () => Power.request("reboot")
        }];
        if (!reminding)
            actions.unshift({
                identifier: "snooze",
                text: isZh ? "稍后提醒" : Tr.tr("Snooze"),
                invoke: () => root.entry?.close()
            });

        if (entry) {
            entry.summary = summary;
            entry.body = body;
            entry.actions = actions;
            return;
        }
        const created = notification.createObject(root, {
            handle: -1,
            token: "yuos-update",
            appName: isZh ? "系统更新" : Tr.tr("System Updates"),
            appIcon: "com.yuos.Settings",
            summary,
            body,
            actions,
            expireTimeout: 0,
            prompt: true,
            popup: true
        });
        // Dismissing it, Snooze or Pick a time without scheduling asks again in an hour.
        created.closedChanged.connect(() => {
            if (root.entry === created) {
                root.entry = null;
                root.snoozedUntil = Date.now() + 3600000;
            }
        });
        entry = created;
        Notifs.list = [created, ...Notifs.list];
    }

    Component {
        id: notification

        NotifData {}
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

    Timer {
        interval: 60000
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: scan.running = true
    }
}
