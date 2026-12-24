import QtQuick
import QtQuick.Shapes
import qs.services

// How far something is, from 0 to 1. Below 0 nobody knows, and an arc goes round.
Item {
    id: root

    property real progress: -1
    property real thickness: 2.5
    property color color: Quiet.accentInk
    property color track: Quiet.selected
    property real turn: 0

    NumberAnimation on turn {
        running: root.progress < 0 && root.visible && !Motion.reduced
        loops: Animation.Infinite
        from: 0
        to: 360
        duration: 1100
    }

    Spring {
        id: sweep

        target: root.progress < 0 ? 0.28 : Math.min(1, root.progress)
        stiffness: 120
        damping: 22
        precision: 0.001
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer

        ShapePath {
            strokeColor: root.track
            strokeWidth: root.thickness
            fillColor: "transparent"
            PathAngleArc {
                centerX: root.width / 2
                centerY: root.height / 2
                radiusX: (root.width - root.thickness) / 2
                radiusY: radiusX
                sweepAngle: 360
            }
        }
    }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer

        ShapePath {
            strokeColor: root.color
            strokeWidth: root.thickness
            capStyle: ShapePath.RoundCap
            fillColor: "transparent"
            PathAngleArc {
                centerX: root.width / 2
                centerY: root.height / 2
                radiusX: (root.width - root.thickness) / 2
                radiusY: radiusX
                startAngle: -90
                sweepAngle: 360 * sweep.value
            }
        }

        rotation: root.progress < 0 ? root.turn : 0
    }
}
