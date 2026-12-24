import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import qs.services

// One line of a menu.
MouseArea {
    id: root

    required property string label
    property string iconSource
    property string drawing
    property string shortcut
    property bool checked
    property color ink: Quiet.ink
    // The menu's highlight, which glides to the row under the pointer.
    property Glide highlight

    Layout.fillWidth: true
    implicitWidth: row.implicitWidth
    implicitHeight: 30
    hoverEnabled: true
    Accessible.role: Accessible.MenuItem
    Accessible.name: label
    onContainsMouseChanged: highlight?.hover(root, containsMouse)

    RowLayout {
        id: row

        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 9
        spacing: 9
        scale: root.pressed ? 0.98 : 1

        Behavior on scale {
            NumberAnimation {
                duration: Motion.ms(90)
            }
        }

        Image {
            visible: root.iconSource !== ""
            Layout.preferredWidth: 16
            Layout.preferredHeight: 16
            source: root.iconSource
            sourceSize: Qt.size(32, 32)
            fillMode: Image.PreserveAspectFit
        }

        ControlIcon {
            visible: root.drawing !== ""
            drawing: root.drawing
            color: root.ink
            weight: 1.4
        }

        Text {
            Layout.fillWidth: true
            text: root.label
            textFormat: Text.PlainText
            color: root.enabled ? root.ink : Quiet.dim
            font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }

        Text {
            visible: root.shortcut !== ""
            text: root.shortcut
            textFormat: Text.PlainText
            color: Quiet.dim
            font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
        }

        ControlIcon {
            visible: root.checked
            size: 13
            weight: 1.8
            color: Quiet.accentInk
            drawing: "M3 8.5 L6.5 12 L13 4.5"
        }
    }
}
