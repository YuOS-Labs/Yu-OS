pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services

MouseArea {
    id: root

    required property NotifData notif
    signal opened

    implicitHeight: content.implicitHeight
    onClicked: {
        root.opened();
        root.notif.open();
    }

    ColumnLayout {
        id: content

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 8

        QuietNotification {
            Layout.fillWidth: true
            appName: root.notif.appName
            summary: root.notif.summary
            body: root.notif.body

            QuietButton {
                visible: Notifs.isError(root.notif)
                implicitWidth: 20
                implicitHeight: 20
                padding: 0
                text: "!"
                onClicked: {
                    root.opened();
                    Notifs.reportIssue(root.notif.summary, root.notif.body);
                }
            }
            QuietButton {
                implicitWidth: 22
                implicitHeight: 22
                padding: 0
                text: "\u00d7"
                enabled: root.notif.confirmed && !root.notif.pending
                onClicked: root.notif.close()
            }
        }

        RowLayout {
            visible: root.notif.actions.length > 0
            Layout.fillWidth: true
            Layout.topMargin: 4
            spacing: 8

            Repeater {
                model: root.notif.actions

                QuietAction {
                    required property var modelData

                    text: modelData.text
                    enabled: !root.notif.closed
                    onClicked: modelData.invoke()
                }
            }
        }
    }
}
