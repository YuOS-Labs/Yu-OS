import QtQuick
import QtQuick.Controls.Basic
import Caelestia.Config
import qs.services

Button {
    id: root

    property bool barTone: false
    property bool suppressHoverBg: false
    property real cornerRadius: Tokens.rounding.small
    padding: 8
    hoverEnabled: true
    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)

    contentItem: Text {
        text: root.text
        color: root.enabled ? (root.barTone ? Quiet.barInk : Quiet.ink) : (root.barTone ? Quiet.barDim : Quiet.dim)
        textFormat: Text.PlainText
        font: root.font
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    background: Rectangle {
        readonly property color fieldCol: root.barTone ? Quiet.barField : Quiet.field
        readonly property color selectedCol: root.barTone ? Quiet.barSelected : Quiet.selected
        readonly property color pressedCol: root.barTone ? Quiet.barPressed : Quiet.pressed
        readonly property color accentCol: root.barTone ? Quiet.barAccent : Quiet.accent

        implicitHeight: 32
        radius: root.cornerRadius
        color: {
            if (root.enabled) {
                if (root.down)
                    return pressedCol;
                if (root.checked || root.highlighted)
                    return selectedCol;
                if (root.hovered && !root.suppressHoverBg)
                    return fieldCol;
            }
            return Qt.alpha(fieldCol, 0);
        }
        border.width: root.visualFocus ? 1 : 0
        border.color: root.visualFocus ? accentCol : "transparent"

        Behavior on color {
            ColorAnimation {
                duration: Tokens.anim.durations.expressiveFastEffects
                easing: Tokens.anim.expressiveFastEffects
            }
        }
    }
}
