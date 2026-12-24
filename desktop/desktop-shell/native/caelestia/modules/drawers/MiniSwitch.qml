import QtQuick
import qs.components
import qs.services

MouseArea {
    id: root

    property bool checked

    signal toggled

    implicitWidth: 38
    implicitHeight: 22
    Accessible.role: Accessible.CheckBox
    Accessible.checked: checked
    onClicked: toggled()

    Spring {
        id: slide

        target: root.checked ? 1 : 0
        damping: 34
        precision: 0.002
    }

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: Qt.tint(Quiet.selected, Qt.alpha(Quiet.accent, Math.max(0, Math.min(1, slide.value))))
        opacity: root.enabled ? 1 : 0.5

        Rectangle {
            property real wide: root.pressed ? 22 : 18

            x: 2 + slide.value * (parent.width - wide - 4)
            y: 2
            width: wide
            height: 18
            radius: 9
            color: "#ffffff"
            border.width: 1
            border.color: Qt.rgba(0, 0, 0, 0.08)

            Behavior on wide {
                NumberAnimation {
                    duration: Motion.ms(110)
                }
            }
        }
    }
}
