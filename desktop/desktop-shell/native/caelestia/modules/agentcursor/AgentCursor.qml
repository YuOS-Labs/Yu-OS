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

    property bool active: false
    property bool takeoverFlash: false
    property string statusHint: ""
    property string targetMonitor: ""
    property real cursorX: -100
    property real cursorY: -100
    property bool hasCursor: false
    property real rippleX: -100
    property real rippleY: -100
    property real rippleProgress: 1.0
    property var trailPoints: []
    property string hyprSock2Path: ""

    readonly property bool isZh: {
        const loc = `${Qt.locale().name || Quickshell.env("LANG") || ""}`.toLowerCase();
        return loc.startsWith("zh");
    }

    function appendTrail(x: real, y: real): void {
        const next = trailPoints.slice(-18);
        next.push({ x, y });
        trailPoints = next;
    }

    function handleEvent(line: string): void {
        const prefix = "yuos-agent-cursor>>";
        if (!line.startsWith(prefix))
            return;
        const payload = line.slice(prefix.length).trim();
        if (!payload)
            return;
        const parts = payload.split(",");
        const kind = parts[0];

        if (kind === "active") {
            takeoverFlash = false;
            statusHint = "";
            active = true;
            idleTimer.restart();
        } else if (kind === "move" || kind === "click") {
            const mon = parts[1] || "";
            const tx = Number(parts[2]);
            const ty = Number(parts[3]);
            if (!isFinite(tx) || !isFinite(ty))
                return;
            takeoverFlash = false;
            statusHint = "";
            active = true;
            targetMonitor = mon;
            if (!hasCursor) {
                cursorX = tx;
                cursorY = ty;
                hasCursor = true;
                trailPoints = [{ x: tx, y: ty }];
            } else {
                cursorX = tx;
                cursorY = ty;
            }
            if (kind === "click") {
                rippleX = tx;
                rippleY = ty;
                rippleAnim.restart();
            }
            idleTimer.restart();
        } else if (kind === "key") {
            takeoverFlash = false;
            statusHint = parts.slice(1).join(",");
            active = true;
            idleTimer.restart();
        } else if (kind === "takeover") {
            idleTimer.stop();
            hasCursor = false;
            trailPoints = [];
            statusHint = "";
            takeoverFlash = true;
            active = true;
            takeoverHideTimer.restart();
        }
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
        repeat: false
        onTriggered: {
            root.active = false;
            root.hasCursor = false;
            root.trailPoints = [];
            root.statusHint = "";
        }
    }

    Timer {
        id: takeoverHideTimer
        interval: 1600
        repeat: false
        onTriggered: {
            root.takeoverFlash = false;
            root.active = false;
        }
    }

    Timer {
        id: trailSampleTimer
        interval: 20
        running: root.active && root.hasCursor
        repeat: true
        onTriggered: {
            if (root.trailPoints.length > 0) {
                const last = root.trailPoints[root.trailPoints.length - 1];
                if (Math.hypot(animatedCursor.x - last.x, animatedCursor.y - last.y) > 2.5) {
                    root.appendTrail(animatedCursor.x, animatedCursor.y);
                } else if (root.trailPoints.length > 1) {
                    root.trailPoints = root.trailPoints.slice(1);
                }
            }
        }
    }

    Item {
        id: animatedCursor
        x: root.cursorX
        y: root.cursorY

        Behavior on x {
            enabled: root.hasCursor
            NumberAnimation {
                duration: 155
                easing.type: Easing.OutCubic
            }
        }

        Behavior on y {
            enabled: root.hasCursor
            NumberAnimation {
                duration: 155
                easing.type: Easing.OutCubic
            }
        }
    }

    NumberAnimation {
        id: rippleAnim
        target: root
        property: "rippleProgress"
        from: 0.0
        to: 1.0
        duration: 420
        easing.type: Easing.OutCubic
    }

    Variants {
        model: root.active ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isTargetScreen: root.targetMonitor === "" || modelData.name === root.targetMonitor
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

            Canvas {
                id: trailCanvas
                anchors.fill: parent
                visible: overlay.isTargetScreen && root.hasCursor

                readonly property var points: root.trailPoints
                onPointsChanged: requestPaint()

                onPaint: {
                    const ctx = getContext("2d");
                    ctx.clearRect(0, 0, width, height);
                    const pts = root.trailPoints;
                    if (!pts || pts.length < 2)
                        return;
                    ctx.lineCap = "round";
                    ctx.lineJoin = "round";
                    for (let i = 1; i < pts.length; ++i) {
                        const t = i / pts.length;
                        ctx.beginPath();
                        ctx.moveTo(pts[i - 1].x, pts[i - 1].y);
                        ctx.lineTo(pts[i].x, pts[i].y);
                        ctx.strokeStyle = `rgba(10, 132, 255, ${(t * 0.62).toFixed(3)})`;
                        ctx.lineWidth = 1.5 + t * 4.5;
                        ctx.stroke();
                    }
                }
            }

            Rectangle {
                visible: overlay.isTargetScreen && root.rippleProgress < 0.99
                x: root.rippleX - width * 0.5
                y: root.rippleY - height * 0.5
                width: 14 + root.rippleProgress * 42
                height: width
                radius: width * 0.5
                color: Qt.rgba(0.04, 0.52, 1.0, (1.0 - root.rippleProgress) * 0.22)
                border.width: 2.2
                border.color: Qt.rgba(0.04, 0.52, 1.0, (1.0 - root.rippleProgress) * 0.85)
            }

            Item {
                visible: overlay.isTargetScreen && root.hasCursor
                x: animatedCursor.x
                y: animatedCursor.y

                Rectangle {
                    x: -10
                    y: -10
                    width: 20
                    height: 20
                    radius: 10
                    color: Qt.rgba(0.04, 0.52, 1.0, 0.28)
                }

                Shape {
                    width: 22
                    height: 24
                    preferredRendererType: Shape.CurveRenderer

                    ShapePath {
                        fillColor: "#0a84ff"
                        strokeColor: "#ffffff"
                        strokeWidth: 1.8
                        joinStyle: ShapePath.RoundJoin
                        startX: 1
                        startY: 1
                        PathLine { x: 1; y: 19 }
                        PathLine { x: 6.2; y: 14.5 }
                        PathLine { x: 10.5; y: 21.5 }
                        PathLine { x: 13.4; y: 20 }
                        PathLine { x: 9.2; y: 13 }
                        PathLine { x: 16; y: 12.6 }
                        PathLine { x: 1; y: 1 }
                    }
                }
            }

            Rectangle {
                visible: overlay.isFocusedScreen || overlay.isTargetScreen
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
                    : Qt.rgba(0.04, 0.52, 1.0, 0.55)

                Row {
                    id: pillRow
                    anchors.centerIn: parent
                    spacing: 8

                    Rectangle {
                        width: 8
                        height: 8
                        radius: 4
                        anchors.verticalCenter: parent.verticalCenter
                        color: root.takeoverFlash ? "#30d158" : "#0a84ff"
                    }

                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        color: Quiet.ink
                        font.family: "Inter"
                        font.pixelSize: 12
                        font.weight: Font.Medium
                        text: {
                            if (root.takeoverFlash)
                                return root.isZh ? "已交还控制" : "Control returned";
                            const base = root.isZh
                                ? "Agent 正在操作 · 动鼠标或双击 Esc 接管"
                                : "Agent active · Move mouse or press Esc twice to take over";
                            return root.statusHint ? `${base}  [${root.statusHint}]` : base;
                        }
                    }
                }
            }
        }
    }
}
