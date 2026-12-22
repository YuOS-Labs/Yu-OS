pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Services.Notifications
import Caelestia.Config

QtObject {
    id: notif

    // Set for ordinary Linux apps, which notify over D-Bus. Other entries come from the Host.
    property Notification remote: null
    property double handle
    property string token
    property bool popup
    property bool closed
    property bool confirmed
    property bool pending
    property bool ephemeral: remote?.transient ?? false
    property var locks: new Set()
    property string summary: remote?.summary ?? ""
    property string body: remote?.body ?? ""
    property string appName: remote ? remote.appName || Quiet.title(remote.desktopEntry) : ""
    property string source
    property string sessionId
    property int urgency: remote?.urgency ?? NotificationUrgency.Normal
    property int expireTimeout: urgency === NotificationUrgency.Critical ? 0 : remote?.expireTimeout ?? -1
    readonly property list<var> actions: remote ? [...remote.actions].filter(a => a.identifier !== "default" && a.text) : []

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
        if (!popup && ephemeral && confirmed && !pending && !closed)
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
        popup = Notifs.mayPopup();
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
            Notifs.feedback(notif, "activated", { action: "default" });
            Notifs.openSource(notif);
        }
        popup = false;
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

    function retire(): void {
        popup = false;
        closed = true;
        if (locks.size === 0 && Notifs.list.includes(notif)) {
            Notifs.list = Notifs.list.filter(n => n !== notif);
            destroy();
        }
    }
}
