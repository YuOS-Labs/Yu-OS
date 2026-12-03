pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import qs.components
import qs.services
import qs.utils

Rectangle {
    id: root

    required property Brightness.Monitor monitor
    required property string kind
    readonly property bool interacting: hoverHandler.hovered || barMouse.pressed

    readonly property bool isMic: kind === "mic"
    readonly property bool isBrightness: kind === "brightness"
    readonly property bool isMuted: isBrightness ? false : (isMic ? Audio.sourceMuted : Audio.muted)
    readonly property real rawValue: isBrightness
        ? (monitor?.brightness ?? 0)
        : (isMic ? Audio.sourceVolume : Audio.volume)
    readonly property real displayValue: isMuted ? 0 : rawValue
    readonly property real fillRatio: Math.max(0, Math.min(1, displayValue))
    readonly property color accentColor: {
        if (isMuted)
            return Quiet.dim;
        if (!isBrightness && !isMic && rawValue > 1.0)
            return "#F5A524";
        return Quiet.accent;
    }
    readonly property string iconName: {
        if (isBrightness)
            return `brightness_${Math.max(1, Math.min(7, Math.round(rawValue * 6) + 1))}`;
        if (isMic)
            return Icons.getMicVolumeIcon(Audio.sourceVolume, Audio.sourceMuted);
        return Icons.getVolumeIcon(Audio.volume, Audio.muted);
    }

    function applyValue(v: real): void {
        const clamped = Math.max(0, Math.min(1, v));
        if (isBrightness) {
            monitor?.setBrightness(Math.max(0.01, clamped));
        } else if (isMic) {
            Audio.setSourceVolume(clamped);
        } else {
            Audio.setVolume(clamped);
        }
    }

    function stepValue(delta: int): void {
        if (isBrightness) {
            if (!monitor)
                return;
            const step = GlobalConfig.services.brightnessIncrement;
            monitor.setBrightness(monitor.brightness + (delta > 0 ? step : -step));
        } else if (isMic) {
            if (delta > 0)
                Audio.incrementSourceVolume();
            else
                Audio.decrementSourceVolume();
        } else {
            if (delta > 0)
                Audio.incrementVolume();
            else
                Audio.decrementVolume();
        }
    }

    implicitWidth: 248
    implicitHeight: 44
    radius: 10
    color: Quiet.panel
    border.width: 1
    border.color: Quiet.floatingLine

    Rectangle {
        width: 3
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.topMargin: 8
        anchors.bottomMargin: 8
        radius: 3
        color: root.accentColor
    }

    HoverHandler {
        id: hoverHandler
    }

    WheelHandler {
        onWheel: event => root.stepValue(event.angleDelta.y)
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 16
        anchors.rightMargin: 14
        spacing: 12

        Rectangle {
            implicitWidth: 26
            implicitHeight: 26
            radius: 13
            color: !root.isBrightness && iconMouse.containsMouse ? Quiet.field : "transparent"

            MaterialIcon {
                anchors.centerIn: parent
                text: root.iconName
                color: root.accentColor
                grade: Quiet.light ? 0 : -25
                fontStyle: Tokens.font.icon.medium
            }

            MouseArea {
                id: iconMouse

                anchors.fill: parent
                enabled: !root.isBrightness
                hoverEnabled: enabled
                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                onClicked: Audio.setMuted(root.isMic, !root.isMuted)
            }
        }

        Item {
            id: bar

            Layout.fillWidth: true
            Layout.preferredHeight: 24

            Rectangle {
                id: track

                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.right: parent.right
                height: 4
                radius: 2
                color: Quiet.field

                Rectangle {
                    anchors.left: parent.left
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    width: Math.round(track.width * root.fillRatio)
                    radius: 2
                    color: root.accentColor

                    Behavior on width {
                        enabled: !barMouse.pressed
                        NumberAnimation {
                            duration: 70
                            easing.type: Easing.OutCubic
                        }
                    }
                }
            }

            MouseArea {
                id: barMouse

                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onPressed: mouse => root.applyValue(mouse.x / width)
                onPositionChanged: mouse => {
                    if (pressed)
                        root.applyValue(mouse.x / width);
                }
            }
        }

        Text {
            Layout.preferredWidth: 36
            horizontalAlignment: Text.AlignRight
            text: `${Math.round(root.displayValue * 100)}%`
            color: root.isMuted ? Quiet.dim : Quiet.ink
            font.pixelSize: 12
            font.weight: Font.DemiBold
            textFormat: Text.PlainText
        }
    }
}
