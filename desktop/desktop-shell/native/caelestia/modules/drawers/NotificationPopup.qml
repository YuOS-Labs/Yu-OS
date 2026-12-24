pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Services.Notifications
import qs.services

QuietPopup {
    id: root

    readonly property list<NotifData> latest: Notifs.popups.slice(0, 3)
    // Outlives latest while the panel fades out.
    property list<NotifData> entries

    shown: latest.length > 0
    overFullscreen: latest.some(n => n.urgency === NotificationUrgency.Critical && n.remote)
    onLatestChanged: {
        if (latest.length > 0 || !visible)
            entries = latest;
    }
    onVisibleChanged: {
        if (!visible)
            entries = latest;
    }

    Connections {
        target: root.menu

        function onPageChanged(): void {
            if (root.menu.page === "notifications" || root.menu.page === "notificationhistory")
                [...Notifs.popups].forEach(n => n.popup = false);
        }
    }

    Binding {
        when: root.hovered && root.opened
        target: Notifs
        property: "held"
        value: true
    }

    Repeater {
        model: ScriptModel {
            values: [...root.entries]
        }

        ColumnLayout {
            id: entry

            required property NotifData modelData
            required property int index

            Layout.fillWidth: true
            spacing: 8

            Component.onCompleted: modelData.lock(this)
            Component.onDestruction: modelData?.unlock(this)

            Rectangle {
                visible: entry.index > 0
                Layout.fillWidth: true
                implicitHeight: 1
                color: Quiet.line
            }
            NotificationEntry {
                Layout.fillWidth: true
                notif: entry.modelData
            }
        }
    }
}
