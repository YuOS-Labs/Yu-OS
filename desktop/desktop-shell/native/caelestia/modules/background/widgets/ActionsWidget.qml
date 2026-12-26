pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.State
import qs.services

Face {
    id: root

    Grid {
        anchors.fill: parent
        anchors.margins: 10
        columns: 2
        spacing: 8

        Repeater {
            model: [
                { icon: "screenshot_region", tint: "#0a84ff", active: false },
                { icon: "lock", tint: "#17a56b", active: false },
                { icon: "bedtime", tint: "#ff9f0a", active: Quiet.nightLightActive },
                { icon: "contrast", tint: "#7a5cff", active: !Quiet.light }
            ]

            Rectangle {
                id: action

                required property var modelData
                required property int index

                width: (root.width - 28) / 2
                height: width
                radius: 16
                color: modelData.active ? modelData.tint : Qt.alpha(modelData.tint, mouse.containsMouse ? 0.24 : 0.14)

                Behavior on color {
                    ColorAnimation {
                        duration: Motion.ms(140)
                    }
                }

                Symbol {
                    anchors.centerIn: parent
                    text: action.modelData.icon
                    size: 32
                    color: action.modelData.active ? "#ffffff" : action.modelData.tint
                }

                MouseArea {
                    id: mouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: [
                        () => ShellState.screenshotRequested(),
                        () => ScreenLock.request(),
                        () => Quiet.toggleNightLight(),
                        () => Quiet.toggleAppearance()
                    ][action.index]()
                }
            }
        }
    }
}
