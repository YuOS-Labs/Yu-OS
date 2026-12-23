pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia.I18n
import qs.components.containers
import qs.services

Scope {
    id: root

    // Same outline as the user's Bibata pointer, so it reads as a second mouse; the colour says whose.
    readonly property string arrow: "M 3.83 2.33 A 2.46 2.46 0 0 0 -0.22 4.20 L -0.22 16.79 A 2.91 2.91 0 0 0 4.78 18.82 L 5.73 17.83 A 5.60 5.60 0 0 1 9.22 16.16 L 12.16 15.88 A 2.91 2.91 0 0 0 13.78 10.76 Z"

    property bool working: false
    property bool takeoverFlash: false
    property string statusHint: ""
    property string hyprSock2Path: ""
    readonly property bool active: working || takeoverFlash || mice.count > 0

    function indexOf(id: string): int {
        for (let i = 0; i < mice.count; ++i) {
            if (mice.get(i).mouse === id)
                return i;
        }
        return -1;
    }

    // The compositor moves the Agent's mice for real; this only draws them where they are.
    function handleEvent(line: string): void {
        const prefix = "yuos-agent-cursor>>";
        if (!line.startsWith(prefix))
            return;
        const [kind, id, monitor, ...rest] = line.slice(prefix.length).trim().split(",");
        const i = indexOf(id ?? "");
        if (kind === "gone") {
            if (i >= 0)
                mice.remove(i);
            return;
        }
        if (kind === "takeover") {
            working = false;
            statusHint = "";
            takeoverFlash = true;
            takeoverHideTimer.restart();
            return;
        }

        takeoverFlash = false;
        working = true;
        idleTimer.restart();
        const [x, y, w, h] = rest.map(Number);
        if (kind === "at") {
            if (i < 0)
                mice.append({ mouse: id, monitor, px: x, py: y, presses: 0, boxX: 0, boxY: 0, boxW: 0, boxH: 0 });
            else
                mice.set(i, { monitor, px: x, py: y, boxW: 0 });
        } else if (kind === "box" && i >= 0) {
            mice.set(i, { boxX: x, boxY: y, boxW: w, boxH: h });
        } else if (kind === "press" && i >= 0) {
            mice.setProperty(i, "presses", mice.get(i).presses + 1);
        }
        statusHint = kind === "key" ? id : kind === "active" ? "" : statusHint;
    }

    ListModel {
        id: mice
    }

    Component.onCompleted: {
        discoverProc.running = true;
    }

    Process {
        id: discoverProc
        command: [
            "/bin/sh", "-c",
            "for f in \"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}\"/hypr/*/.socket2.sock; do [ -S \"$f\" ] && printf '%s\\n' \"$f\" && break; done"
        ]
        stdout: SplitParser {
            onRead: line => {
                const p = (line || "").trim();
                if (p)
                    root.hyprSock2Path = p;
            }
        }
    }

    Timer {
        id: reconnectTimer
        interval: 2000
        repeat: false
        onTriggered: {
            if (!root.hyprSock2Path)
                discoverProc.running = true;
            else
                eventSock.connected = true;
        }
    }

    Socket {
        id: eventSock
        path: root.hyprSock2Path
        connected: root.hyprSock2Path !== ""
        onConnectedChanged: {
            if (!connected && root.hyprSock2Path !== "")
                reconnectTimer.restart();
        }
        parser: SplitParser {
            onRead: line => root.handleEvent(line)
        }
    }

    Timer {
        id: idleTimer
        interval: 12000
        onTriggered: {
            root.working = false;
            root.statusHint = "";
        }
    }

    Timer {
        id: takeoverHideTimer
        interval: 1600
        onTriggered: root.takeoverFlash = false
    }

    Variants {
        model: root.active ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isFocusedScreen: Boolean(Hypr.monitorFor(modelData)?.focused)

            screen: modelData
            name: "yuos-agent-cursor"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

            // Empty input mask: fully click-through so it never blocks physical input or visual clicks.
            mask: Region {}

            Repeater {
                model: mice

                Item {
                    id: pointer

                    required property string monitor
                    required property real px
                    required property real py
                    required property real boxX
                    required property real boxY
                    required property real boxW
                    required property real boxH
                    required property int presses
                    property bool thinking: false

                    function stir(): void {
                        thinking = false;
                        quiet.restart();
                    }

                    anchors.fill: parent
                    visible: monitor === overlay.modelData.name
                    onPxChanged: stir()
                    onPyChanged: stir()
                    onPressesChanged: {
                        stir();
                        press.restart();
                    }

                    Timer {
                        id: quiet
                        interval: 900
                        running: true
                        onTriggered: pointer.thinking = true
                    }

                    Rectangle {
                        x: pointer.boxX - 2
                        y: pointer.boxY - 2
                        width: pointer.boxW + 4
                        height: pointer.boxH + 4
                        radius: 8
                        color: "transparent"
                        border.width: 2
                        border.color: Quiet.accent
                        opacity: pointer.boxW > 0 && !pointer.thinking ? 1 : 0

                        Behavior on opacity {
                            NumberAnimation {
                                duration: 140
                            }
                        }
                    }

                    Item {
                        x: pointer.px
                        y: pointer.py

                        Shape {
                            id: halo

                            x: 7 - 26
                            y: 10 - 26
                            opacity: 0
                            preferredRendererType: Shape.CurveRenderer

                            ShapePath {
                                strokeWidth: -1
                                fillGradient: RadialGradient {
                                    centerX: 26
                                    centerY: 26
                                    centerRadius: 26
                                    focalX: 26
                                    focalY: 26

                                    GradientStop {
                                        position: 0
                                        color: Quiet.accent
                                    }
                                    GradientStop {
                                        position: 1
                                        color: Qt.alpha(Quiet.accent, 0)
                                    }
                                }

                                PathAngleArc {
                                    centerX: 26
                                    centerY: 26
                                    radiusX: 26
                                    radiusY: 26
                                    sweepAngle: 360
                                }
                            }

                            SequentialAnimation on opacity {
                                running: pointer.visible && pointer.thinking
                                loops: Animation.Infinite
                                onStopped: halo.opacity = 0

                                NumberAnimation {
                                    to: 0.55
                                    duration: 700
                                    easing.type: Easing.InOutSine
                                }
                                NumberAnimation {
                                    to: 0.12
                                    duration: 700
                                    easing.type: Easing.InOutSine
                                }
                            }
                        }

                        Rectangle {
                            id: ripple

                            property real progress: 1

                            x: -width / 2
                            y: -height / 2
                            width: 8 + 44 * progress
                            height: width
                            radius: width / 2
                            color: "transparent"
                            border.width: 2.2
                            border.color: Quiet.accent
                            opacity: 0.8 * (1 - progress)
                        }

                        Shape {
                            id: arrowShape

                            transformOrigin: Item.TopLeft
                            preferredRendererType: Shape.CurveRenderer

                            ShapePath {
                                fillColor: "#ffffff"
                                strokeColor: "#ffffff"
                                strokeWidth: 3.6
                                joinStyle: ShapePath.RoundJoin

                                PathSvg {
                                    path: root.arrow
                                }
                            }

                            ShapePath {
                                fillColor: Quiet.accent
                                strokeWidth: -1

                                PathSvg {
                                    path: root.arrow
                                }
                            }
                        }

                        ParallelAnimation {
                            id: press

                            NumberAnimation {
                                target: ripple
                                property: "progress"
                                from: 0
                                to: 1
                                duration: 480
                                easing.type: Easing.OutCubic
                            }
                            SequentialAnimation {
                                NumberAnimation {
                                    target: arrowShape
                                    property: "scale"
                                    to: 0.85
                                    duration: 60
                                }
                                NumberAnimation {
                                    target: arrowShape
                                    property: "scale"
                                    to: 1
                                    duration: 140
                                }
                            }
                        }
                    }
                }
            }

            Rectangle {
                visible: overlay.isFocusedScreen
                anchors.top: parent.top
                anchors.topMargin: 58
                anchors.horizontalCenter: parent.horizontalCenter
                height: 30
                width: pillRow.implicitWidth + 24
                radius: 15
                color: Quiet.light ? Qt.rgba(0.98, 0.98, 0.99, 0.90) : Qt.rgba(0.11, 0.12, 0.15, 0.88)
                border.width: 1
                border.color: root.takeoverFlash
                    ? Qt.rgba(0.19, 0.82, 0.35, 0.7)
                    : Qt.alpha(Quiet.accent, 0.55)

                Row {
                    id: pillRow
                    anchors.centerIn: parent
                    spacing: 8

                    Rectangle {
                        width: 8
                        height: 8
                        radius: 4
                        anchors.verticalCenter: parent.verticalCenter
                        color: root.takeoverFlash ? "#30d158" : Quiet.accent
                    }

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        color: Quiet.ink
                        font.family: "Inter"
                        font.pixelSize: 12
                        font.weight: Font.Medium
                        text: {
                            if (root.takeoverFlash)
                                return Tr.tr("Control returned");
                            const base = Tr.tr("AI is working · Click its window or press Esc twice to take over");
                            return root.statusHint ? `${base}  [${root.statusHint}]` : base;
                        }
                    }
                }
            }
        }
    }
}
