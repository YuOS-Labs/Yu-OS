import QtQuick
import qs.services

// A slider whose track shows the colours it chooses from.
Item {
    id: root

    property real value: 0
    property alias gradient: track.gradient
    property color knob

    signal moved(real value)
    signal settled

    implicitHeight: 20

    Rectangle {
        id: track

        anchors.verticalCenter: parent.verticalCenter
        width: parent.width
        height: 12
        radius: 6
        antialiasing: true
    }

    Rectangle {
        x: root.value * (root.width - width)
        width: 20
        height: 20
        radius: 10
        color: root.knob
        border.width: 3
        border.color: "#ffffff"
        antialiasing: true

        Rectangle {
            anchors.fill: parent
            radius: 10
            color: "transparent"
            border.width: 1
            border.color: Qt.rgba(0, 0, 0, 0.18)
            antialiasing: true
        }
    }

    MouseArea {
        function choose(x: real): void {
            root.moved(Math.max(0, Math.min(1, (x - 10) / (width - 20))));
        }

        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        preventStealing: true
        onPressed: mouse => choose(mouse.x)
        onPositionChanged: mouse => choose(mouse.x)
        onReleased: root.settled()
    }
}
