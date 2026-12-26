pragma ComponentBehavior: Bound

import QtQuick
import qs.services

Face {
    id: root

    readonly property color tint: "#ff5a4f"

    Ring {
        id: dial

        anchors.horizontalCenter: parent.horizontalCenter
        y: 11
        width: 122
        height: 122
        thickness: 10
        value: WidgetHub.pomoRemaining / (Quiet.dockPomodoroMinutes * 60)
        color: root.tint

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 34
            text: WidgetHub.formatPomo(WidgetHub.pomoRemaining)
            color: root.ink
            font.family: root.numerals
            font.pixelSize: 30
            font.weight: Font.DemiBold
        }

        Symbol {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 71
            text: WidgetHub.pomoRunning ? "pause" : "play_arrow"
            size: 24
            color: root.tint
        }

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: WidgetHub.togglePomodoro()
        }
    }

    Row {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 9
        spacing: 4

        Repeater {
            model: WidgetHub.pomoPresets

            Rectangle {
                id: preset

                required property int modelData
                readonly property bool chosen: Quiet.dockPomodoroMinutes === modelData

                width: 33
                height: 22
                radius: 11
                color: chosen ? Qt.alpha(root.tint, 0.16) : "transparent"

                Text {
                    anchors.centerIn: parent
                    text: preset.modelData
                    color: preset.chosen ? root.tint : root.dim
                    font.pixelSize: 12
                    font.weight: preset.chosen ? Font.Bold : Font.Medium
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: Quiet.setDockPomodoroMinutes(preset.modelData)
                }
            }
        }
    }
}
