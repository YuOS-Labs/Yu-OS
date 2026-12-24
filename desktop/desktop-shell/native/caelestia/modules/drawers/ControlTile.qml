import QtQuick
import Quickshell.Widgets
import Caelestia.Config
import qs.components
import qs.services

// A switch in the control center. Its colour spreads from where it was pressed and shrinks
// back to there; changed from elsewhere, from the icon.
Item {
    id: root

    required property string title
    required property string drawing
    property bool toggled
    property bool hasMore
    readonly property real iconCenter: 22
    property point origin: Qt.point(iconCenter, height / 2)
    readonly property real reach: Math.hypot(Math.max(origin.x, width - origin.x), Math.max(origin.y, height - origin.y)) + 2

    // Turns white as the colour passes.
    function inkAt(x: real): color {
        const covered = reach * fill.value - Math.abs(x - origin.x);
        return Qt.tint(Quiet.ink, Qt.rgba(1, 1, 1, Math.max(0, Math.min(1, 0.5 + covered / 36))));
    }

    signal clicked
    signal moreClicked

    implicitHeight: 48
    scale: press.value
    Accessible.role: Accessible.CheckBox
    Accessible.name: title
    Accessible.checked: toggled

    Spring {
        id: press

        target: main.pressed || more.pressed ? 0.965 : 1
        damping: 30
        precision: 0.0005
    }

    Spring {
        id: fill

        target: root.toggled ? 1 : 0
        stiffness: 300
        damping: 33
        precision: 0.001
    }

    Rectangle {
        anchors.fill: parent
        radius: Quiet.tileRadius
        color: main.containsMouse ? Quiet.selected : Quiet.field

        Behavior on color {
            ColorAnimation {
                duration: Motion.ms(120)
            }
        }
    }

    ClippingRectangle {
        anchors.fill: parent
        visible: fill.value > 0.002
        radius: Quiet.tileRadius
        color: "transparent"

        Rectangle {
            x: root.origin.x - radius
            y: root.origin.y - radius
            width: 2 * radius
            height: width
            radius: root.reach * Math.max(0, fill.value)
            color: main.containsMouse ? Qt.lighter(Quiet.accent, 1.08) : Quiet.accent
        }
    }

    ControlIcon {
        x: root.iconCenter - width / 2
        anchors.verticalCenter: parent.verticalCenter
        drawing: root.drawing
        color: root.inkAt(root.iconCenter)
    }

    Text {
        anchors.left: parent.left
        anchors.leftMargin: root.iconCenter + 17
        anchors.right: parent.right
        anchors.rightMargin: root.hasMore ? 34 : 12
        anchors.verticalCenter: parent.verticalCenter
        text: root.title
        textFormat: Text.PlainText
        color: root.inkAt(x + Math.min(width, implicitWidth) / 2)
        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
        font.weight: Font.Medium
        elide: Text.ElideRight
    }

    // Long enough for a switch such as Wi-Fi to answer.
    Timer {
        id: forget

        interval: 4000
        onTriggered: root.origin = Qt.point(root.iconCenter, root.height / 2)
    }

    MouseArea {
        id: main

        anchors.fill: parent
        hoverEnabled: true
        onPressed: mouse => {
            root.origin = Qt.point(mouse.x, mouse.y);
            forget.restart();
        }
        onClicked: root.clicked()
    }

    MouseArea {
        id: more

        visible: root.hasMore
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: 34
        hoverEnabled: true
        onClicked: root.moreClicked()

        Rectangle {
            anchors.centerIn: parent
            anchors.horizontalCenterOffset: -2
            width: 24
            height: 24
            radius: 12
            color: Qt.alpha(root.inkAt(root.width - 17), more.containsMouse ? 0.14 : 0)

            Behavior on color {
                ColorAnimation {
                    duration: Motion.ms(120)
                }
            }

            ControlIcon {
                anchors.centerIn: parent
                size: 13
                weight: 1.8
                color: root.inkAt(root.width - 17)
                opacity: 0.8
                drawing: "M6 3.5 L10.5 8 L6 12.5"
            }
        }
    }
}
