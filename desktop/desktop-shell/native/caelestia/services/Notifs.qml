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
    // Not list<var>: its items are live references, so taking the first one and
    // then shortening the list would send the next one instead.
    property var events: []
    property var exchange: null
    property bool unavailable: false
    property bool applyingPreferences: false
    property bool held: false
    // null when the Host could not be read.
    property var history: []
    readonly property bool historyLoading: historyReader.running
    // Closed notifications of ordinary Linux apps, which are never written to disk.
    property var appHistory: []
    property int toastCount: 0

    function hasFullscreen(): bool {
        return Hypr.monitors.values.some(m => m.activeWorkspace?.toplevels.values.some(t => t.lastIpcObject.fullscreen > 1));
    }

    // A critical one, such as a ringing alarm, waits for an answer and always shows.
    function mayPopup(appName: string, critical = false): bool {
        return critical || !PersistentState.doNotDisturb && Quiet.notificationsMutedUntil(appName) === 0
            && (GlobalConfig.notifs.fullscreen !== NotifsFullscreen.Off || !hasFullscreen());
    }

    // See Quiet.notificationsMutedUntil. What the app has on screen goes to the drawer.
    function mute(appName: string, until: real): void {
        Quiet.muteNotifications(appName, until);
        popups.filter(n => n.appName === appName && n.urgency !== NotificationUrgency.Critical)
            .forEach(n => n.popup = false);
    }

    function enqueue(event: var, next = false): void {
        if (unavailable)
            return;
        events = next ? [event, ...events] : [...events, event];
        Qt.callLater(pump);
    }

    // The entry goes away at once; the Host is only told about it.
    function feedback(n: NotifData, kind: string, fields: var): void {
        if (n.closed)
            return;
        enqueue(Object.assign({ kind, handle: n.handle, token: n.token }, fields));
        n.retire();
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
        retry.start();
    }

    // Send what is queued, or wait until the Host has something to show.
    function next(): void {
        if (events.length > 0)
            Qt.callLater(pump);
        else
            waiter.running = true;
    }

    function presented(n: NotifData): void {
        enqueue({
            kind: "presented", handle: n.handle, token: n.token,
            card: n.ephemeral ? null : JSON.stringify({
                version: 1, id: n.handle, source_label: Array.from(n.appName).slice(0, 256).join(""),
                title: Array.from(n.summary).slice(0, 2048).join(""),
                body: [{ text: Array.from(n.body).slice(0, 16384).join("") }],
                activation: "default", icon: null, group_icon: null
            })
        }, true);
    }

    function accept(reply: var): void {
        exchange = null;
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
        if (command.kind === "present" && n) {
            // The Host asks again when the first answer was lost.
            presented(n);
        } else if (command.kind === "present") {
            Quiet.rememberNotificationApp(command.app_name,
                command.source.startsWith("app:") ? command.source.slice(4) : command.icon ?? "", command.icon ?? "");
            if (root.isOff(command.app_name) || (!root.isError(command) && root.isSourceAppFocused(command))) {
                enqueue({
                    kind: "closed", handle: command.handle, token: command.token,
                    reason: "dismissed"
                }, true);
                return;
            }
            const popup = mayPopup(command.app_name);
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
                copy: command.copy ?? "",
                popup
            });
            list = [entry, ...list];
            if (popup)
                Sounds.play(root.isError(command) ? "error" : "notification");
            presented(entry);
            if (entry.ephemeral && !popup)
                entry.expire();
        } else if (command.kind === "close" || command.kind === "dismiss") {
            n?.retire();
            events = events.filter(event => event.handle !== command.handle || event.token !== command.token);
            enqueue({
                kind: "closed", handle: command.handle, token: command.token,
                reason: command.kind === "dismiss" ? "dismissed" : "closed"
            }, true);
        } else if (command.kind === "activate" && n) {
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
        const entries = [...notClosed];
        // Empty the list once instead of rebuilding it for every entry.
        list = [];
        entries.forEach(n => n.close());
    }

    function loadHistory(): void {
        historyReader.running = true;
    }

    // A toast is gone in seconds, so the Host keeps the ones that report an error.
    function keepToast(toast: Toast): void {
        if (toast.type !== Toast.Error && !["error", "vpn_key_alert", "lock"].includes(toast.icon))
            return;
        const title = Array.from(toast.title.replace(/\s+/g, " ")).slice(0, 240).join("");
        const body = Array.from(toast.message || toast.title).slice(0, 4000).join("");
        Quickshell.execDetached(["/usr/local/bin/yu", "__error-notify", title, body, "--silent"]);
    }

    NotificationServer {
        actionsSupported: true
        persistenceSupported: true
        onNotification: n => {
            const appName = n.appName || Quiet.title(n.desktopEntry);
            const critical = n.urgency === NotificationUrgency.Critical;
            Quiet.rememberNotificationApp(appName, n.desktopEntry || n.appName, n.appIcon);
            if (root.isOff(appName)
                || (!critical && !n.lastGeneration && root.isFocused([appName, n.desktopEntry, n.appIcon])))
                return;
            const popup = !n.lastGeneration && root.mayPopup(appName, critical);
            if (n.transient && !popup)
                return;
            n.tracked = true;
            root.list = [notification.createObject(root, { remote: n, popup }), ...root.list];
            if (popup && !n.hints["suppress-sound"])
                Sounds.play("notification");
        }
    }

    Timer {
        id: retry

        interval: 5000
        onTriggered: root.pump()
    }

    Process {
        id: waiter

        command: ["/usr/local/bin/yu", "__notification-wait"]
        onExited: exitCode => exitCode === 0 ? root.pump() : retry.start()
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
                root.next();
            } catch (error) {
                root.failed();
            }
        }
        onRunningChanged: {
            if (!running && root.exchange !== null)
                root.failed();
        }
    }

    Process {
        id: historyReader

        command: ["/usr/local/bin/yu", "__notification-history"]
        stdout: StdioCollector { id: historyOutput }

        onExited: exitCode => {
            if (exitCode !== 0) {
                root.history = null;
                return;
            }
            const open = root.notClosed.filter(n => n.remote && !n.ephemeral).map(n => n.snapshot());
            root.history = [...JSON.parse(historyOutput.text), ...open, ...root.appHistory].sort((a, b) => b.time - a.time);
        }
    }

    Connections {
        target: Toaster

        // Also emitted when a toast leaves; a new one is always first.
        function onToastsChanged(): void {
            const count = Toaster.toasts.length;
            if (count > root.toastCount)
                root.keepToast(Toaster.toasts[0]);
            root.toastCount = count;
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

    function isOff(appName: string): bool {
        return Quiet.notificationsMutedUntil(appName) === Infinity;
    }

    // An app's notification does not pop up over its own focused window.
    function isFocused(names: var): bool {
        if (ScreenLock.locked)
            return false;
        const rawCls = `${ToplevelManager.activeToplevel?.appId ?? ""}`;
        if (!rawCls)
            return false;
        const cls = root.normalizeAppToken(rawCls);
        const dockId = root.normalizeAppToken(Quiet.dockId(rawCls));
        const title = root.normalizeAppToken(Quiet.title(Quiet.dockId(rawCls)));
        const shortId = dockId.startsWith("com.yuos.") ? dockId.slice("com.yuos.".length) : cls;
        const yuosHyphen = shortId ? `yuos-${shortId}` : "";
        return names.some(raw => {
            const name = root.normalizeAppToken(raw);
            return name && [cls, dockId, title, shortId, yuosHyphen].includes(name);
        });
    }

    function isSourceAppFocused(command: var): bool {
        if (!command)
            return false;
        // Only the Agent and apps show their own notifications in a window;
        // reminders, automations and system notifications always pop up, and so
        // does a coding agent that waits while the window may show another chat.
        if (command.source !== "agent" && !command.source.startsWith("app:"))
            return false;
        const appName = root.normalizeAppToken(command.app_name);
        const iconName = root.normalizeAppToken(command.icon);
        const sourceName = root.normalizeAppToken(command.source);
        const eventKind = `${command.event_kind || ""}`.toLowerCase();
        if (eventKind.startsWith("trigger.") || eventKind.startsWith("cron.")
            || eventKind === "agent.external.permission"
            || appName === "yu os automations" || appName === "yu os reminders") {
            return false;
        }
        const summaryText = `${command.summary || ""}`.toLowerCase();
        const isAgentNotif = appName === "agent" || appName === "yu os agent" || appName === "yu agent"
            || appName === "com.yuos.agent" || iconName === "com.yuos.agent" || sourceName === "agent"
            || /^agent task /i.test(summaryText);
        const cls = root.normalizeAppToken(ToplevelManager.activeToplevel?.appId);
        if (isAgentNotif && ["com.yuos.agent", "yuos-agent", "yuos-agent-ui"].includes(cls))
            return true;
        return root.isFocused([appName, iconName, sourceName]);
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
