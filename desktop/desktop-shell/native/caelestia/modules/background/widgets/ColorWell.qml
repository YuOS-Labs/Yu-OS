import QtQuick
import qs.services

// One selectable colour. The well with no colour opens the custom sliders.
Rectangle {
    id: root

    property bool chosen: false
    property color from: "transparent"
    property color to: from
    property bool custom: false

    signal picked

    radius: height / 2
    color: "transparent"
    border.width: chosen ? 2 : 0
    border.color: Quiet.accent

    Rectangle {
        anchors.fill: parent
        anchors.margins: 3
        radius: Math.max(0, root.radius - 3)
        antialiasing: true
        border.width: 1
        border.color: Quiet.light ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.18)
        gradient: root.custom ? rainbow : plain

        Gradient {
            id: plain

            GradientStop {
                position: 0
                color: root.from
            }
            GradientStop {
                position: 1
                color: root.to
            }
        }

        Gradient {
            id: rainbow

            orientation: Gradient.Horizontal

            GradientStop {
                position: 0
                color: "#ff5a5a"
            }
            GradientStop {
                position: 0.33
                color: "#ffd84d"
            }
            GradientStop {
                position: 0.66
                color: "#3fc7c0"
            }
            GradientStop {
                position: 1
                color: "#8a5cff"
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: root.picked()
    }
}
