pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import qs.services

Item {
    id: mark

    required property int btnSize
    required property real logoScale
    property real magScale: 1.0

    readonly property string phase: Quiet.agentVoicePhase
    readonly property bool active: phase !== "idle"
    property real bar0: 1.0
    property real bar1: 1.0
    property real bar2: 1.0
    property real smoothEnergy: 0.0
    property real dotScale: 1.0
    property real haloAlpha: 0.0
    property real elapsed: 0.0
    property bool returning: false

    onActiveChanged: {
        if (active) {
            returning = false;
        } else {
            returning = true;
        }
    }

    FrameAnimation {
        id: anim

        running: !Quiet.agentAvatar && (mark.active || mark.returning)
        onTriggered: {
            const dt = Math.min(0.05, Math.max(0.001, anim.frameTime));
            mark.elapsed += dt;
            const t = mark.elapsed;
            const targetE = mark.phase === "listening" ? Math.min(1.0, Quiet.agentVoicePeak * 2.6) : 0.0;
            const blend = Math.min(1.0, dt * 15.0);
            mark.smoothEnergy += (targetE - mark.smoothEnergy) * blend;
            const e = mark.smoothEnergy;

            let t0 = 1.0;
            let t1 = 1.0;
            let t2 = 1.0;
            let td = 1.0;
            let th = 0.0;

            if (mark.phase === "listening") {
                const w0 = 0.5 + 0.5 * Math.sin(t * 6.4);
                const w1 = 0.5 + 0.5 * Math.sin(t * 8.2 + 1.5);
                const w2 = 0.5 + 0.5 * Math.sin(t * 5.6 + 3.0);
                const boost = 0.72 + e * 0.28;
                t0 = 0.26 + (0.82 * boost) * w0;
                t1 = 0.26 + (0.98 * boost) * w1;
                t2 = 0.26 + (1.18 * boost) * w2;
                td = 1.06 + (0.20 + e * 0.24) * (0.5 + 0.5 * Math.sin(t * 6.0));
                th = 0.14 + e * 0.14;
            } else if (mark.phase === "thinking") {
                t0 = 0.30 + 0.72 * (0.5 + 0.5 * Math.sin(t * 5.4));
                t1 = 0.30 + 0.84 * (0.5 + 0.5 * Math.sin(t * 5.4 - 1.15));
                t2 = 0.30 + 0.96 * (0.5 + 0.5 * Math.sin(t * 5.4 - 2.30));
                td = 1.0 + 0.18 * (0.5 + 0.5 * Math.sin(t * 4.2));
                th = 0.10 + 0.05 * (0.5 + 0.5 * Math.sin(t * 4.2));
            } else if (mark.phase === "speaking") {
                const p0 = (t / 0.9) % 1.0;
                const p1 = ((t + 0.25) / 0.7) % 1.0;
                const p2 = ((t + 0.5) / 1.1) % 1.0;
                t0 = 1.0 - 0.32 * (1.0 - Math.cos(Math.PI * 2 * p0));
                t1 = 1.0 - 0.34 * (1.0 - Math.cos(Math.PI * 2 * p1));
                t2 = 1.0 - 0.36 * (1.0 - Math.cos(Math.PI * 2 * p2));
                td = 1.0 + 0.12 * (0.5 + 0.5 * Math.sin(t * 5.0));
                th = 0.09;
            }

            const k = Math.min(1.0, dt * (mark.active ? 18.0 : 12.0));
            mark.bar0 += (t0 - mark.bar0) * k;
            mark.bar1 += (t1 - mark.bar1) * k;
            mark.bar2 += (t2 - mark.bar2) * k;
            mark.dotScale += (td - mark.dotScale) * k;
            mark.haloAlpha += (th - mark.haloAlpha) * k;

            if (!mark.active
                && Math.abs(1.0 - mark.bar0) < 0.005
                && Math.abs(1.0 - mark.bar1) < 0.005
                && Math.abs(1.0 - mark.bar2) < 0.005
                && mark.haloAlpha < 0.005) {
                mark.bar0 = 1.0;
                mark.bar1 = 1.0;
                mark.bar2 = 1.0;
                mark.dotScale = 1.0;
                mark.haloAlpha = 0.0;
                mark.returning = false;
            }
        }
    }

    AgentAvatar {
        anchors.centerIn: parent
        width: Math.round(mark.btnSize * 0.86 * mark.magScale)
        height: width
        visible: !!sprite
        sprite: Quiet.agentAvatar
        outline: Quiet.agentAvatarCatalog.outline
        mouthOpen: Quiet.agentAvatarCatalog.mouthOpen
        phase: mark.phase
    }

    Rectangle {
        anchors.centerIn: parent
        width: mark.btnSize - 2
        height: mark.btnSize - 2
        radius: 7
        visible: !Quiet.agentAvatar && mark.haloAlpha > 0.004
        color: Qt.alpha("#005CFE", mark.haloAlpha)
        border.width: 1
        border.color: Qt.alpha("#005CFE", Math.min(0.65, mark.haloAlpha * 2.4))
    }

    Item {
        anchors.centerIn: parent
        width: 24
        height: 24
        scale: mark.logoScale * mark.magScale
        visible: !Quiet.agentAvatar

        Shape {
            anchors.fill: parent
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                strokeColor: Quiet.barInk
                strokeWidth: 2.643
                capStyle: ShapePath.RoundCap
                fillColor: "transparent"
                startX: 2.822
                startY: 20.013
                PathLine {
                    x: 2.822 + (11.577 - 2.822) * mark.bar0
                    y: 20.013 + (3.546 - 20.013) * mark.bar0
                }
            }
            ShapePath {
                strokeColor: Quiet.barInk
                strokeWidth: 2.496
                capStyle: ShapePath.RoundCap
                fillColor: "transparent"
                startX: 8.990
                startY: 20.013
                PathLine {
                    x: 8.990 + (14.643 - 8.990) * mark.bar1
                    y: 20.013 + (9.381 - 20.013) * mark.bar1
                }
            }
            ShapePath {
                strokeColor: Quiet.barInk
                strokeWidth: 2.35
                capStyle: ShapePath.RoundCap
                fillColor: "transparent"
                startX: 14.864
                startY: 20.013
                PathLine {
                    x: 14.864 + (18.449 - 14.864) * mark.bar2
                    y: 20.013 + (13.271 - 20.013) * mark.bar2
                }
            }
        }
        Rectangle {
            x: 19.563
            y: 18.838
            width: 2.937
            height: width
            radius: width / 2
            scale: mark.dotScale
            color: "#005CFE"
        }
    }
}
