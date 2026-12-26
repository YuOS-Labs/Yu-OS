pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property var queue: []
    readonly property var current: queue.length > 0 ? queue[0] : null
    readonly property bool active: current !== null
    property var asked: null

    function displayNameFor(appClass: string, appTitle: string): string {
        if (appClass) {
            const norm = Quiet.dockId(appClass) || appClass;
            const resolved = Quiet.title(norm);
            if (resolved && resolved !== norm)
                return resolved;
        }
        if (appTitle)
            return appTitle;
        if (appClass)
            return appClass;
        return Tr.tr("Application");
    }

    function dropSocket(conn: var): void {
        const next = [];
        for (let i = 0; i < queue.length; ++i) {
            if (queue[i].conn !== conn)
                next.push(queue[i]);
        }
        if (next.length !== queue.length)
            queue = next;
    }

    function respond(choice: string): void {
        if (!current)
            return;
        const item = current;
        queue = queue.slice(1);
        if (item.damaged)
            return;
        if (item.stopped) {
            // What is left of the app can't draw its window any more.
            const relaunch = choice === "reopen" ? item.dockId : "";
            if (Hypr.toplevels.values.some(window => window.pid === item.pid))
                quitProc.createObject(root, { pid: item.pid, relaunch }).running = true;
            else if (relaunch)
                DesktopMenu.launch(relaunch);
            return;
        }
        try {
            if (item.conn && item.conn.connected) {
                item.conn.write(JSON.stringify({ choice }) + "\n");
                item.conn.flush();
            }
        } catch (err) {}
    }

    function handleMessage(line: string, conn: var): void {
        const trimmed = (line || "").trim();
        if (!trimmed)
            return;
        let msg = null;
        try {
            msg = JSON.parse(trimmed);
        } catch (err) {
            return;
        }
        if (!msg || typeof msg !== "object")
            return;

        if (msg.event === "memory_kill") {
            const window = Hypr.toplevels.values.find(w => w.pid > 0 && msg.pids?.includes(w.pid));
            const appClass = window?.lastIpcObject.class ?? "";
            const procName = window ? displayNameFor(appClass, window.title) : `${msg.name || "process"}`;
            const mib = Number(msg.freed_mib) || 0;
            const sizeLabel = mib >= 1024
                ? `${(mib / 1024).toFixed(1)} GB`
                : `${Math.round(mib)} MB`;
            if (window && !msg.recovers) {
                const item = {
                    conn: null,
                    pid: window.pid,
                    appClass,
                    appTitle: window.title,
                    label: procName,
                    stopped: sizeLabel,
                    dockId: Quiet.dockId(appClass)
                };
                queue = queue.filter(other => other.pid !== item.pid).concat([item]);
                return;
            }
            const title = Tr.tr("Force-quit %1").arg(procName);
            const body = Tr.tr("Exceeded memory safety limit · freed %1").arg(sizeLabel);
            Toaster.toast(title, body, "memory", Toast.Warning);
            return;
        }

        if (msg.event === "app_damaged") {
            const item = {
                conn: null,
                appClass: `${msg.app}`,
                appTitle: `${msg.name}`,
                label: displayNameFor(`${msg.app}`, `${msg.name}`),
                damaged: true,
                inStore: msg.in_store === true
            };
            queue = queue.filter(other => !(other.damaged && other.appClass === item.appClass)).concat([item]);
            return;
        }

        if (msg.event === "anr_open") {
            const pid = Number(msg.pid) || 0;
            const appClass = `${msg.app_class || ""}`.trim();
            const appTitle = `${msg.app_title || ""}`.trim();
            const filtered = queue.filter(item => !(pid > 0 && item.pid === pid));
            filtered.push({
                conn,
                pid,
                appClass,
                appTitle,
                label: displayNameFor(appClass, appTitle)
            });
            queue = filtered;
        }
    }

    Component {
        id: quitProc

        Process {
            id: quit

            required property int pid
            required property string relaunch

            command: ["/usr/bin/timeout", "4", "/bin/sh", "-c",
                "kill $0; for i in 1 2 3 4 5; do sleep 0.2; kill -0 $0 || exit; done; kill -9 $0; sleep 0.2", `${pid}`]
            onExited: {
                if (relaunch)
                    DesktopMenu.launch(relaunch);
                quit.destroy();
            }
        }
    }

    SocketServer {
        id: server

        active: true
        path: `${Quickshell.env("XDG_RUNTIME_DIR") || "/tmp"}/yuos-anr-dialog.sock`
        handler: Socket {
            id: conn

            onConnectedChanged: {
                if (!connected)
                    root.dropSocket(conn);
            }
            parser: SplitParser {
                onRead: line => root.handleMessage(line, conn)
            }
        }
    }

    // The App on screen, which stays there while the prompt fades out.
    Binding on asked {
        when: root.current !== null
        restoreMode: Binding.RestoreNone
        value: root.current
    }

    Prompt {
        id: prompt

        readonly property string stopped: root.asked?.stopped ?? ""
        readonly property bool damaged: root.asked?.damaged ?? false
        readonly property string mainChoice: damaged ? "close" : !stopped ? "terminate" : Quiet.desktopEntry(root.asked?.dockId ?? "") ? "reopen" : "close"
        readonly property string otherChoice: stopped || damaged ? "close" : "wait"

        name: "yuos-anr"
        shown: root.active
        picture: root.asked ? Quiet.appIcon(root.asked.appClass, root.asked.appTitle) : ""
        badge: "M8 3 V9 M8 12.6 V12.8"
        badgeColor: "#ff3b30"
        title: (damaged ? Tr.tr("“%1” is damaged and can't be opened") : stopped ? Tr.tr("“%1” was closed by the system") : Tr.tr("“%1” is not responding")).arg(root.asked?.label ?? "")
        message: stopped ? Tr.tr("Memory ran out. It was using %1.").arg(stopped) : root.asked?.inStore ? Tr.tr("Reinstall it from the App Store.") : ""
        onAccepted: root.respond(mainChoice)
        onRejected: root.respond(otherChoice)

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 6

            PromptButton {
                label: prompt.mainChoice === "reopen" ? Tr.tr("Reopen") : prompt.mainChoice === "close" ? Tr.tr("OK") : Tr.tr("Force Quit")
                primary: true
                tint: prompt.stopped || prompt.damaged ? Quiet.accent : "#ff3b30"
                onClicked: root.respond(prompt.mainChoice)
            }
            PromptButton {
                visible: prompt.mainChoice !== prompt.otherChoice
                label: prompt.stopped ? Tr.tr("Quit") : Tr.tr("Wait")
                onClicked: root.respond(prompt.otherChoice)
            }
        }
    }
}
