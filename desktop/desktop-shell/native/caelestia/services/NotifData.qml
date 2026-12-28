pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Services.Notifications
import Caelestia.Config
import Caelestia.I18n

QtObject {
    id: notif

    // Set for ordinary Linux apps, which notify over D-Bus. Other entries come from the Host.
    property Notification remote: null
    property double handle
    property string token
    property bool popup
    property bool closed
    property bool ephemeral: remote?.transient ?? false
    property var locks: new Set()
    property string summary: remote?.summary ?? ""
    property string body: remote?.body ?? ""
    property string appName: remote ? remote.appName || Quiet.title(remote.desktopEntry) : ""
    property string source
    readonly property string appId: remote ? remote.desktopEntry : source.replace(/^app:/, "")
    readonly property string picture: remote?.image ?? ""
    property string sessionId
    // Offered with a Copy button, such as a sign-in code.
    property string copy
    property int urgency: remote?.urgency ?? NotificationUrgency.Normal
    property int expireTimeout: urgency === NotificationUrgency.Critical ? 0 : remote?.expireTimeout ?? -1
    // Rings until it is stopped, so the lock screen offers its buttons too.
    readonly property bool alarm: remote?.hints["category"] === "x-yuos.alarm"
    // Its App is locked, so what it says is not shown.
    readonly property bool hidden: !alarm && AppLock.hides(appId, appName)
    readonly property list<var> actions: remote ? [...remote.actions].filter(a => a.identifier !== "default" && a.text)
        : copy ? [{ text: Tr.tr("Copy"), invoke: () => copyText() }] : []

    readonly property double time: Date.now()

    readonly property RetainableLock remoteLock: RetainableLock {
        object: notif.remote
        locked: true
    }

    readonly property Connections remoteChanges: Connections {
        target: notif.remote

        function onSummaryChanged(): void {
            notif.updated();
        }
        function onBodyChanged(): void {
            notif.updated();
        }
        function onClosed(): void {
            notif.retire();
        }
    }

    readonly property Timer timer: Timer {
        running: notif.popup && !Notifs.held && notif.expireTimeout !== 0
        interval: notif.expireTimeout > 0 ? notif.expireTimeout : GlobalConfig.notifs.defaultExpireTimeout
        onTriggered: notif.expire()
    }

    function expire(): void {
        popup = false;
        if (!ephemeral || closed)
            return;
        if (remote)
            remote.expire();
        else
            Notifs.feedback(notif, "closed", { reason: "expired" });
    }

    onPopupChanged: {
        if (!popup && ephemeral && !closed)
            Qt.callLater(expire);
    }

    function lock(item: Item): void {
        locks.add(item);
    }

    function unlock(item: Item): void {
        locks.delete(item);
        // The item still reads this entry until it is gone.
        if (closed)
            Qt.callLater(retire);
    }

    function updated(): void {
        popup = Notifs.mayPopup(appName, remote?.urgency === NotificationUrgency.Critical);
        if (timer.running)
            timer.restart();
    }

    function open(): void {
        if (closed)
            return;
        const action = remote ? [...remote.actions].find(a => a.identifier === "default") : null;
        if (action) {
            action.invoke();
        } else if (remote) {
            if (remote.desktopEntry)
                Quiet.activate(remote.desktopEntry);
            remote.dismiss();
        } else {
            Notifs.openSource(notif);
            Notifs.feedback(notif, "activated", { action: "default" });
        }
        popup = false;
    }

    function copyText(): void {
        Quickshell.clipboardText = copy;
        close();
    }

    function close(): void {
        if (closed)
            return;
        if (remote)
            remote.dismiss();
        else
            Notifs.feedback(notif, "closed", { reason: "dismissed" });
        popup = false;
    }

    function snapshot(): var {
        return { appId, appName, summary, body, time };
    }

    function retire(): void {
        if (!closed && remote && !ephemeral)
            Notifs.appHistory = [snapshot(), ...Notifs.appHistory].slice(0, 100);
        closed = true;
        popup = false;
        if (locks.size > 0)
            return;
        if (Notifs.list.includes(notif))
            Notifs.list = Notifs.list.filter(n => n !== notif);
        destroy();
    }
}
