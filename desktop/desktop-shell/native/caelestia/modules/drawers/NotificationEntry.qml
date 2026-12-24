pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.I18n
import qs.components
import qs.services

Item {
    id: root

    required property NotifData notif
    property bool showTime: false

    signal opened
    signal dismissed

    implicitHeight: content.implicitHeight

    HoverHandler {
        id: hover
    }

    TapHandler {
        onTapped: {
            root.opened();
            root.notif.open();
        }
    }

    ColumnLayout {
        id: content

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 10

        QuietNotification {
            Layout.fillWidth: true
            appName: root.notif.appName
            icon: Quiet.appIcon(root.notif.appId, root.notif.appName)
            picture: root.notif.picture
            summary: root.notif.summary
            body: root.notif.body
            time: root.showTime && !hover.hovered ? Time.time(new Date(root.notif.time)) : ""

            Tool {
                visible: hover.hovered && Notifs.isError(root.notif)
                drawing: "M8 3 V9.5 M8 12.6 V12.8"
                Accessible.name: Tr.tr("Report a bug")
                onClicked: {
                    root.opened();
                    Notifs.reportIssue(root.notif.summary, root.notif.body);
                }
            }
            Tool {
                visible: hover.hovered
                drawing: "M4.5 4.5 L11.5 11.5 M11.5 4.5 L4.5 11.5"
                Accessible.name: Tr.tr("Close")
                onClicked: root.dismissed()
            }
        }

        RowLayout {
            visible: root.notif.actions.length > 0
            Layout.fillWidth: true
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

    component Tool: QuietButton {
        id: tool

        required property string drawing

        implicitWidth: 20
        implicitHeight: 20
        cornerRadius: 10
        padding: 0

        contentItem: Item {
            ControlIcon {
                anchors.centerIn: parent
                size: 12
                weight: 1.8
                color: Quiet.dim
                drawing: tool.drawing
            }
        }
    }
}
