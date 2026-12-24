pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Shapes
import Caelestia.Config
import qs.services

Rectangle {
    id: root

    required property Brightness.Monitor monitor
    required property string kind
    readonly property bool interacting: hoverHandler.hovered || (!isIm && barMouse.pressed)

    readonly property bool isIm: kind === "im"
    readonly property bool isMic: kind === "mic"
    readonly property bool isBrightness: kind === "brightness"
    readonly property bool isMuted: (isIm || isBrightness) ? false : (isMic ? Audio.sourceMuted : Audio.muted)
    readonly property real rawValue: isBrightness
        ? (monitor?.brightness ?? 0)
        : (isMic ? Audio.sourceVolume : Audio.volume)
    readonly property real displayValue: isMuted ? 0 : rawValue
    readonly property real fillRatio: Math.max(0, Math.min(1, displayValue))
    readonly property color accentColor: {
        if (isIm)
            return Ime.active ? Quiet.accent : Quiet.dim;
        if (isMuted)
            return Quiet.dim;
        if (!isBrightness && !isMic && rawValue > 1.0)
            return "#F5A524";
        return Quiet.accent;
    }
    readonly property string iconPath: {
        if (isIm)
            return "M8 2.2 A5.8 5.8 0 1 1 7.99 2.2 Z M2.4 8 H13.6 M8 2.2 C6.1 4.2 6.1 11.8 8 13.8 M8 2.2 C9.9 4.2 9.9 11.8 8 13.8";
        if (isBrightness)
            return "M8 5.2 A2.8 2.8 0 1 1 7.99 5.2 Z M8 1.5 V3.1 M8 12.9 V14.5 M1.5 8 H3.1 M12.9 8 H14.5 M3.4 3.4 L4.5 4.5 M11.5 11.5 L12.6 12.6 M12.6 3.4 L11.5 4.5 M4.5 11.5 L3.4 12.6";
        if (isMic)
            return isMuted
                ? "M6 4.5 A2 2 0 0 1 10 4.5 V7.5 M4.2 8 A3.8 3.8 0 0 0 10.6 10.7 M8 11.8 V14 M5.8 14 H10.2 M2.2 2.2 L13.8 13.8"
                : "M6 4.5 A2 2 0 0 1 10 4.5 V8 A2 2 0 0 1 6 8 Z M4.2 8 A3.8 3.8 0 0 0 11.8 8 M8 11.8 V14 M5.8 14 H10.2";
        if (isMuted || rawValue <= 0)
            return "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.8 L14.4 10.2 M14.4 5.8 L11.2 10.2";
        if (rawValue >= 0.5)
            return "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.1 5.6 Q12.8 8 11.1 10.4 M12.7 3.8 Q15.2 8 12.7 12.2";
        return "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.1 5.6 Q12.8 8 11.1 10.4";
    }

    function applyValue(v: real): void {
        if (isIm)
            return;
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
        if (isIm)
            return;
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

    implicitWidth: isIm ? 76 : 224
    implicitHeight: isIm ? 34 : 38
    radius: 9
    color: Quiet.light ? "#ffffff" : "#16181e"
    border.width: 1
    border.color: Quiet.light ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.09)

    RectangularShadow {
        anchors.fill: parent
        radius: parent.radius
        blur: 16
        spread: -2
        offset.y: 4
        color: Quiet.light ? Qt.rgba(0, 0, 0, 0.11) : Qt.rgba(0, 0, 0, 0.42)
        z: -1
    }

    Rectangle {
        x: 6
        width: 3
        height: 16
        anchors.verticalCenter: parent.verticalCenter
        radius: 1.5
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
        anchors.leftMargin: 15
        anchors.rightMargin: 13
        spacing: root.isIm ? 7 : 10

        Rectangle {
            Layout.alignment: Qt.AlignVCenter
            implicitWidth: 22
            implicitHeight: 22
            radius: 11
            color: !root.isIm && !root.isBrightness && iconMouse.containsMouse ? Quiet.field : "transparent"

            Shape {
                anchors.centerIn: parent
                width: 15
                height: 15
                preferredRendererType: Shape.CurveRenderer

                ShapePath {
                    strokeColor: root.accentColor
                    strokeWidth: 1.45
                    capStyle: ShapePath.RoundCap
                    joinStyle: ShapePath.RoundJoin
                    fillColor: "transparent"
                    PathSvg { path: root.iconPath }
                }
            }

            MouseArea {
                id: iconMouse

                anchors.fill: parent
                enabled: !root.isIm && !root.isBrightness
                hoverEnabled: enabled
                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                onClicked: Audio.setMuted(root.isMic, !root.isMuted)
            }
        }

        Item {
            id: bar

            visible: !root.isIm
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignVCenter
            Layout.preferredHeight: 22

            Rectangle {
                id: track

                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.right: parent.right
                height: 4
                radius: 2
                color: Quiet.light ? Qt.rgba(0, 0, 0, 0.09) : Qt.rgba(1, 1, 1, 0.14)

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
                            duration: Motion.ms(70)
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
            Layout.alignment: Qt.AlignVCenter
            Layout.preferredWidth: root.isIm ? -1 : 32
            Layout.fillWidth: root.isIm
            horizontalAlignment: root.isIm ? Text.AlignHCenter : Text.AlignRight
            text: root.isIm ? Ime.label : `${Math.round(root.displayValue * 100)}%`
            color: root.isMuted ? Quiet.dim : Quiet.ink
            font.family: Tokens.font.body.small.family
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: root.isIm ? Font.DemiBold : Font.Medium
            textFormat: Text.PlainText
            renderType: Text.NativeRendering
        }
    }
}
