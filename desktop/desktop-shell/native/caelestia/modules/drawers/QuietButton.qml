import QtQuick
import QtQuick.Controls.Basic
import Caelestia.Config
import qs.services

Button {
    id: root

    property bool barTone: false
    property bool glassCard: false
    property bool suppressHoverBg: false
    property real cornerRadius: Tokens.rounding.small
    padding: 8
    hoverEnabled: true
    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
    scale: glassCard && root.enabled && root.down ? 0.94 : 1.0

    Behavior on scale {
        NumberAnimation {
            duration: 120
            easing.type: Easing.OutCubic
        }
    }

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
        readonly property bool isLight: root.barTone ? Quiet.barPalette.light : Quiet.light
        readonly property color fieldCol: root.barTone ? Quiet.barField : Quiet.field
        readonly property color selectedCol: root.barTone ? Quiet.barSelected : Quiet.selected
        readonly property color pressedCol: root.barTone ? Quiet.barPressed : Quiet.pressed
        readonly property color accentCol: root.barTone ? Quiet.barAccent : Quiet.accent

        implicitHeight: 32
        radius: root.cornerRadius
        color: {
            if (root.glassCard) {
                if (!root.enabled)
                    return isLight ? Qt.rgba(1, 1, 1, 0.28) : Qt.rgba(1, 1, 1, 0.03);
                if (root.down)
                    return isLight ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.16);
                if (root.checked || root.highlighted)
                    return isLight ? Qt.alpha(accentCol, 0.14) : Qt.alpha(accentCol, 0.24);
                if (root.hovered)
                    return isLight ? Qt.rgba(1, 1, 1, 0.86) : Qt.rgba(1, 1, 1, 0.12);
                return isLight ? Qt.rgba(1, 1, 1, 0.56) : Qt.rgba(1, 1, 1, 0.065);
            }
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
        border.width: root.glassCard ? 1 : (root.visualFocus ? 1 : 0)
        border.color: {
            if (root.visualFocus)
                return accentCol;
            if (root.glassCard) {
                if (root.checked || root.highlighted)
                    return Qt.alpha(accentCol, isLight ? 0.35 : 0.45);
                return isLight ? Qt.rgba(15, 23, 42, 0.08) : Qt.rgba(1, 1, 1, 0.11);
            }
            return "transparent";
        }

        // Specular top inner lip for concentric glass tiles (matching Lucent .lb-card)
        Rectangle {
            visible: root.glassCard && parent.width > 12
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.leftMargin: Math.min(parent.radius, parent.width * 0.25)
            anchors.rightMargin: Math.min(parent.radius, parent.width * 0.25)
            anchors.topMargin: 1
            height: 1
            color: parent.isLight ? Qt.rgba(1, 1, 1, 0.75) : Qt.rgba(1, 1, 1, 0.13)
        }

        Behavior on color {
            ColorAnimation {
                duration: Tokens.anim.durations.expressiveFastEffects
                easing: Tokens.anim.expressiveFastEffects
            }
        }
    }
}
