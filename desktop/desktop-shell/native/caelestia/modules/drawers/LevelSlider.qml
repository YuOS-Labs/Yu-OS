import QtQuick
import qs.components
import qs.services

// A level such as volume. The knob stays under the pointer; pulled past an end, the track
// stretches after it and springs back.
Item {
    id: root

    required property string drawing
    required property real reading
    readonly property real shown: Math.max(0, Math.min(1, reading))
    readonly property real knobSize: 18
    property color fill: Quiet.accent
    // Off where the slider already lies on a surface of its own.
    property bool framed: true
    readonly property real travel: Math.max(1, track.width - knobSize)
    property bool dragging: false
    property real dragged: 0
    // How far past an end the pointer pulls, signed.
    property real pull: 0

    signal moved(real value)
    signal iconClicked

    function follow(mouseX: real): void {
        const at = (mouseX - knobSize / 2) / travel;
        dragged = Math.max(0, Math.min(1, at));
        const past = (at - dragged) * travel;
        pull = Math.sign(past) * 14 * (1 - 1 / (1 + Math.abs(past) / 70));
        moved(dragged);
    }

    implicitHeight: 44

    Spring {
        id: level

        target: root.dragging ? root.dragged : root.shown
        animated: !root.dragging
        precision: 0.0005
    }

    Spring {
        id: stretch

        target: root.pull
        damping: 26
        animated: !root.dragging
    }

    Spring {
        id: grip

        target: root.dragging ? 1 : pointer.containsMouse ? 0.4 : 0
        damping: 30
        precision: 0.002
    }

    Rectangle {
        visible: root.framed
        anchors.fill: parent
        radius: Quiet.tileRadius
        color: Quiet.field
    }

    MouseArea {
        width: 40
        height: parent.height
        onClicked: root.iconClicked()

        ControlIcon {
            x: 22 - width / 2 + Math.min(0, stretch.value) * 0.4
            anchors.verticalCenter: parent.verticalCenter
            drawing: root.drawing
        }
    }

    Item {
        id: track

        anchors.left: parent.left
        anchors.leftMargin: 42
        anchors.right: parent.right
        anchors.rightMargin: 14
        height: parent.height

        Rectangle {
            id: groove

            x: Math.min(0, stretch.value)
            width: parent.width + Math.abs(stretch.value)
            height: 6 + 2 * grip.value - Math.abs(stretch.value) * 0.12
            anchors.verticalCenter: parent.verticalCenter
            radius: height / 2
            color: Quiet.selected

            Rectangle {
                width: Math.max(0, knob.x + knob.width / 2 - groove.x)
                height: parent.height
                radius: parent.radius
                color: root.fill
            }
        }

        Rectangle {
            id: knob

            x: level.value * root.travel + stretch.value
            anchors.verticalCenter: parent.verticalCenter
            width: root.knobSize
            height: root.knobSize
            radius: width / 2
            scale: 1 + 0.12 * grip.value
            color: "#ffffff"
            border.width: 1
            border.color: Qt.rgba(0, 0, 0, 0.12)
        }

        MouseArea {
            id: pointer

            anchors.fill: parent
            hoverEnabled: true
            preventStealing: true
            onPressed: mouse => {
                root.dragging = true;
                root.follow(mouse.x);
            }
            onPositionChanged: mouse => {
                if (pressed)
                    root.follow(mouse.x);
            }
            onReleased: {
                root.dragging = false;
                root.pull = 0;
            }
            onCanceled: {
                root.dragging = false;
                root.pull = 0;
            }
            onWheel: wheel => {
                // A touchpad goes from one end to the other in 500 points.
                const change = wheel.pixelDelta.y / 500 || Math.sign(wheel.angleDelta.y) * 0.05;
                root.moved(Math.max(0, Math.min(1, root.shown + change)));
            }
        }
    }
}
