pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Services.Notifications
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import Caelestia.State
import qs.components.misc

Singleton {
    id: root

    property list<NotifData> list: []
    readonly property list<NotifData> notClosed: list.filter(n => !n.closed)
    readonly property list<NotifData> popups: list.filter(n => n.popup)
    property list<var> events: []
    property var exchange: null
    property bool unavailable: false
    property bool applyingPreferences: false
    property bool held: false

    function hasFullscreen(): bool {
        return Hypr.monitors.values.some(m => m.activeWorkspace?.toplevels.values.some(t => t.lastIpcObject.fullscreen > 1));
    }

    function mayPopup(): bool {
        return !PersistentState.doNotDisturb && !ShellState.anySidebarOpen()
            && (GlobalConfig.notifs.fullscreen !== NotifsFullscreen.Off || !hasFullscreen());
    }

    function enqueue(event: var, next = false): void {
        if (unavailable)
            return;
        events = next ? [event, ...events] : [...events, event];
        Qt.callLater(pump);
    }

    function feedback(n: NotifData, kind: string, fields: var): void {
        if (!n.confirmed || n.pending || n.closed || unavailable)
            return;
        n.pending = true;
        enqueue(Object.assign({ kind, handle: n.handle, token: n.token }, fields));
    }

    function preferences(requestId: var, next = false): void {
        enqueue({
            kind: "preferences",
            request_id: requestId,
            preferences: { version: 1, muted: PersistentState.doNotDisturb }
        }, next);
    }

    function pump(): void {
        if (unavailable || exchange !== null)
            return;
        const event = events[0] ?? null;
        events = events.slice(1);
        exchange = { event };
        client.stdinEnabled = true;
        client.running = true;
    }

    function failed(): void {
        exchange = null;
    }

    function accept(reply: var): void {
        const sent = exchange.event;
        exchange = null;
        if (sent && sent.handle) {
            const entry = list.find(n => n.handle === sent.handle && n.token === sent.token);
            if (entry && sent.kind === "presented") {
                entry.confirmed = true;
                if (entry.ephemeral && !entry.popup)
                    entry.expire();
            } else if (entry && sent.kind === "closed") {
                entry.retire();
            }
        }

        const command = reply.command;
        if (!command)
            return;
        if (command.kind === "preferences") {
            applyingPreferences = true;
            PersistentState.doNotDisturb = command.muted;
            applyingPreferences = false;
            preferences(command.request_id, true);
            return;
        }
        const n = list.find(entry => entry.handle === command.handle && entry.token === command.token);
        if (command.kind === "present" && !n) {
            if (!root.isError(command) && root.isSourceAppOpen(command)) {
                enqueue({
                    kind: "closed", handle: command.handle, token: command.token,
                    reason: "dismissed"
                }, true);
                return;
            }
            const popup = mayPopup();
            const entry = notification.createObject(root, {
                handle: command.handle,
                token: command.token,
                appName: command.app_name,
                source: command.source ?? "",
                sessionId: command.session_id ?? "",
                summary: command.summary,
                body: command.body,
                urgency: command.urgency,
                expireTimeout: command.expire_ms,
                ephemeral: command.transient,
                popup
            });
            list = [entry, ...list];
            if (popup)
                Sounds.play(root.isError(command) ? "error" : "notification");
            enqueue({
                kind: "presented", handle: entry.handle, token: entry.token,
                card: entry.ephemeral ? null : JSON.stringify({
                    version: 1, id: entry.handle, source_label: Array.from(entry.appName).slice(0, 256).join(""),
                    title: Array.from(entry.summary).slice(0, 2048).join(""),
                    body: [{ text: Array.from(entry.body).slice(0, 16384).join("") }],
                    activation: "default", icon: null, group_icon: null
                })
            }, true);
        } else if (command.kind === "close" || command.kind === "dismiss") {
            if (n) {
                n.pending = true;
                n.popup = false;
            }
            events = events.filter(event => event.handle !== command.handle || event.token !== command.token);
            enqueue({
                kind: "closed", handle: command.handle, token: command.token,
                reason: command.kind === "dismiss" ? "dismissed" : "closed"
            }, true);
        } else if (command.kind === "activate" && n && !n.pending) {
            feedback(n, "activated", { action: command.action });
        }
    }

    function openSource(n: NotifData): void {
        const agent = "/usr/local/bin/yuos-agent-ui";
        if (n.source.startsWith("app:"))
            DesktopMenu.activate(n.source.slice(4));
        else if (n.sessionId)
            Quickshell.execDetached([agent, "--session", n.sessionId]);
        else if (["agent", "trigger", "cron", "nudge"].includes(n.source))
            Quickshell.execDetached([agent, "--open-view", "inbox"]);
    }

    function clear(): void {
        [...notClosed].forEach(n => n.close());
    }

    NotificationServer {
        actionsSupported: true
        persistenceSupported: true
        onNotification: n => {
            const popup = !n.lastGeneration && root.mayPopup();
            if (n.transient && !popup)
                return;
            n.tracked = true;
            root.list = [notification.createObject(root, { remote: n, confirmed: true, popup }), ...root.list];
            if (popup && !n.hints["suppress-sound"])
                Sounds.play("notification");
        }
    }

    Timer {
        running: !root.unavailable
        repeat: true
        interval: 1000
        onTriggered: root.pump()
    }

    Process {
        id: client

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/notification_exchange.py")]
        stdout: StdioCollector { id: output }

        onStarted: {
            write(JSON.stringify(root.exchange));
            stdinEnabled = false;
        }
        onExited: exitCode => {
            if (exitCode !== 0) {
                root.failed();
                return;
            }
            try {
                const reply = JSON.parse(output.text);
                if (reply.version !== 1)
                    throw new Error("Unsupported notification presentation version");
                root.accept(reply);
            } catch (error) {
                root.failed();
            }
        }
        onRunningChanged: {
            if (!running && root.exchange !== null)
                root.failed();
        }
    }

    Connections {
        target: PersistentState

        function onDoNotDisturbChanged(): void {
            if (!root.applyingPreferences)
                root.preferences(null);
        }
    }

    CustomShortcut {
        name: "clearNotifs"
        description: "Clear all notifications"
        onPressed: root.clear()
    }

    CustomShortcut {
        name: "toggleDnd"
        description: "Toggle do not disturb"
        onPressed: PersistentState.doNotDisturb = !PersistentState.doNotDisturb
    }

    function normalizeAppToken(raw: string): string {
        return `${raw || ""}`
            .trim()
            .toLowerCase()
            .replace(/^app:/, "")
            .replace(/\.desktop$/, "");
    }

    function isSourceAppOpen(command: var): bool {
        if (!command)
            return false;
        const appName = root.normalizeAppToken(command.app_name);
        const iconName = root.normalizeAppToken(command.icon);
        const sourceName = root.normalizeAppToken(command.source);
        const eventKind = `${command.event_kind || ""}`.toLowerCase();
        // Scheduled reminders and automations must always pop up even when
        // the Agent window is open.
        if (sourceName === "trigger" || sourceName === "cron" || sourceName === "nudge"
            || eventKind.startsWith("trigger.") || eventKind.startsWith("cron.")
            || appName === "yu os automations" || appName === "yu os reminders") {
            return false;
        }
        const summaryText = `${command.summary || ""}`.toLowerCase();
        const isAgentNotif = appName === "agent" || appName === "yu os agent" || appName === "yu agent"
            || appName === "com.yuos.agent" || iconName === "com.yuos.agent" || sourceName === "agent"
            || /^agent task /i.test(summaryText);

        const list = ToplevelManager.toplevels?.values ?? [];
        return list.some(tl => {
            const rawCls = `${tl.appId ?? ""}`;
            if (!rawCls)
                return false;
            const cls = root.normalizeAppToken(rawCls);
            const dockId = root.normalizeAppToken(Quiet.dockId(rawCls));
            const title = root.normalizeAppToken(Quiet.title(Quiet.dockId(rawCls)));
            const shortId = dockId.startsWith("com.yuos.") ? dockId.slice("com.yuos.".length) : cls;
            const yuosHyphen = shortId ? `yuos-${shortId}` : "";

            if (isAgentNotif && (cls === "com.yuos.agent" || cls === "yuos-agent" || cls === "yuos-agent-ui" || dockId === "com.yuos.agent"))
                return true;

            for (const candidate of [appName, iconName, sourceName]) {
                if (!candidate)
                    continue;
                if (candidate === cls || candidate === dockId || candidate === title || candidate === shortId || (yuosHyphen && candidate === yuosHyphen))
                    return true;
            }
            return false;
        });
    }

    // Offers a Yu OS bug report, so not for other apps.
    function isError(notif: var): bool {
        if (!notif || notif.remote)
            return false;
        const summary = `${notif.summary || ""}`;
        if (/(completed|succeeded|finished successfully)/i.test(summary))
            return false;
        if (notif.urgency === NotificationUrgency.Critical || notif.urgency >= 2)
            return true;
        return /(failed|error|unavailable|denied|refused|crash|panic|fault)/i.test(summary);
    }

    function reportIssue(summary: string, body: string): void {
        if (bugReporter.running)
            return;
        bugReporter.command = [
            "/usr/libexec/yuos-bug-report",
            "--title", summary || "System Error",
            "--error", body || summary || "Unknown error"
        ];
        bugReporter.running = true;
    }

    Process {
        id: bugReporter

        onExited: exitCode => {
            if (exitCode === 0)
                DesktopMenu.launch(DesktopMenu.browser);
        }
    }

    Component { id: notification; NotifData {} }

    Component.onCompleted: preferences(null)
}
