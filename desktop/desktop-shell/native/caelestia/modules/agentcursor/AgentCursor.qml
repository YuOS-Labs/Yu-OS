pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.components.containers
import qs.services

Scope {
    id: root

    // Same outline as the user's Bibata pointer, so it reads as a second mouse; the colour says whose.
    readonly property string arrow: "M 3.83 2.33 A 2.46 2.46 0 0 0 -0.22 4.20 L -0.22 16.79 A 2.91 2.91 0 0 0 4.78 18.82 L 5.73 17.83 A 5.60 5.60 0 0 1 9.22 16.16 L 12.16 15.88 A 2.91 2.91 0 0 0 13.78 10.76 Z"

    property bool working: false
    property string statusHint: ""
    property string hyprSock2Path: ""
    // When the Agent last looked at each window, by its identifier.
    property var targets: ({})
    // The windows with a light round them, which stay until it has faded.
    property var lit: []
    readonly property bool active: working || mice.count > 0 || lit.length > 0

    signal canvasEvent(string data)

    function indexOf(id: string): int {
        for (let i = 0; i < mice.count; ++i) {
            if (mice.get(i).mouse === id)
                return i;
        }
        return -1;
    }

    // The compositor moves the Agent's mice for real; this only draws them where they are.
    function handleEvent(line: string): void {
        const canvas = "yuos-agent-canvas>>";
        if (line.startsWith(canvas)) {
            canvasEvent(line.slice(canvas.length).trim());
            return;
        }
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
            finish();
            ShellState.agentReturned();
            return;
        }

        working = true;
        idleTimer.restart();
        const [x, y] = rest.map(Number);
        if (kind === "at") {
            if (i < 0)
                mice.append({ mouse: id, monitor, px: x, py: y, presses: 0 });
            else
                mice.set(i, { monitor, px: x, py: y });
        } else if (kind === "press" && i >= 0) {
            mice.setProperty(i, "presses", mice.get(i).presses + 1);
        }
        statusHint = kind === "key" ? id : kind === "active" ? "" : statusHint;
        if (kind === "active" && id)
            look(id);
    }

    function look(id: string): void {
        const now = Date.now();
        const next = { [id]: now };
        for (const other in targets) {
            if (other !== id && now - targets[other] < idleTimer.interval)
                next[other] = targets[other];
        }
        targets = next;
        if (!lit.includes(id))
            lit = [...lit, id];
    }

    function finish(): void {
        working = false;
        statusHint = "";
        targets = {};
        idleTimer.stop();
    }

    Binding {
        target: ShellState
        property: "agentWork"
        value: root.working ? { hint: root.statusHint } : null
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
        onTriggered: root.finish()
    }

    Variants {
        model: root.active ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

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
                model: ScriptModel {
                    values: root.lit
                }

                AgentBeam {
                    required property string modelData

                    screen: overlay.modelData
                    windowId: modelData
                    on: modelData in root.targets
                    onGone: root.lit = root.lit.filter(id => id !== modelData)
                }
            }

            Repeater {
                model: mice

                Item {
                    id: pointer

                    required property string monitor
                    required property real px
                    required property real py
                    required property int presses
                    property bool thinking: false

                    function stir(): void {
                        thinking = false;
                        quiet.restart();
                    }

                    anchors.fill: parent
                    z: 1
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
                                running: pointer.visible && pointer.thinking && !Motion.reduced
                                loops: Animation.Infinite
                                onStopped: halo.opacity = 0

                                NumberAnimation {
                                    to: 0.55
                                    duration: Motion.ms(700)
                                    easing.type: Easing.InOutSine
                                }
                                NumberAnimation {
                                    to: 0.12
                                    duration: Motion.ms(700)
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
                                duration: Motion.ms(480)
                                easing.type: Easing.OutCubic
                            }
                            SequentialAnimation {
                                NumberAnimation {
                                    target: arrowShape
                                    property: "scale"
                                    to: 0.85
                                    duration: Motion.ms(60)
                                }
                                NumberAnimation {
                                    target: arrowShape
                                    property: "scale"
                                    to: 1
                                    duration: Motion.ms(140)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
