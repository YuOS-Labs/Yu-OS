import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import qs.services

MouseArea {
    id: root

    required property string label
    property bool primary: false
    property color tint: Quiet.accent

    Layout.fillWidth: true
    implicitHeight: 34
    hoverEnabled: true
    opacity: enabled ? 1 : 0.45
    Accessible.role: Accessible.Button
    Accessible.name: label

    Rectangle {
        anchors.fill: parent
        radius: 10
        scale: root.pressed ? 0.98 : 1
        color: root.primary ? (root.pressed ? Qt.darker(root.tint, 1.15) : root.containsMouse ? Qt.lighter(root.tint, 1.12) : root.tint)
            : root.pressed ? Quiet.pressed : root.containsMouse ? Quiet.selected : Quiet.field

        Behavior on scale {
            NumberAnimation {
                duration: Motion.ms(90)
            }
        }
        Behavior on color {
            ColorAnimation {
                duration: Motion.ms(110)
            }
        }

        Text {
            anchors.fill: parent
            anchors.leftMargin: 8
            anchors.rightMargin: 8
            text: root.label
            textFormat: Text.PlainText
            color: root.primary ? "#ffffff" : Quiet.ink
            font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
            font.weight: Font.Medium
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
    }
}
