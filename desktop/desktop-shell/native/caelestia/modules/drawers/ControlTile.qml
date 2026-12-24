import QtQuick
import Caelestia.Config
import qs.components
import qs.services

// A switch in the control center. Turned on, its colour grows out of the icon.
Item {
    id: root

    required property string title
    required property string drawing
    property bool toggled
    property bool hasMore
    readonly property real iconCenter: 22
    readonly property color ink: Qt.tint(Quiet.ink, Qt.rgba(1, 1, 1, Math.max(0, Math.min(1, fill.value))))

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

    Rectangle {
        readonly property real grown: Math.min(1, fill.value)

        visible: grown > 0.002
        x: root.iconCenter * (1 - grown)
        y: parent.height / 2 * (1 - grown)
        width: parent.width * grown
        height: parent.height * grown
        radius: Math.min(height / 2, Quiet.tileRadius)
        color: main.containsMouse ? Qt.lighter(Quiet.accent, 1.08) : Quiet.accent
        opacity: Math.min(1, grown * 4)
    }

    ControlIcon {
        x: root.iconCenter - width / 2
        anchors.verticalCenter: parent.verticalCenter
        drawing: root.drawing
        color: root.ink
    }

    Text {
        anchors.left: parent.left
        anchors.leftMargin: root.iconCenter + 17
        anchors.right: parent.right
        anchors.rightMargin: root.hasMore ? 34 : 12
        anchors.verticalCenter: parent.verticalCenter
        text: root.title
        textFormat: Text.PlainText
        color: root.ink
        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
        font.weight: Font.Medium
        elide: Text.ElideRight
    }

    MouseArea {
        id: main

        anchors.fill: parent
        hoverEnabled: true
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
            color: Qt.alpha(root.ink, more.containsMouse ? 0.14 : 0)

            Behavior on color {
                ColorAnimation {
                    duration: Motion.ms(120)
                }
            }

            ControlIcon {
                anchors.centerIn: parent
                size: 13
                weight: 1.8
                color: root.ink
                opacity: 0.8
                drawing: "M6 3.5 L10.5 8 L6 12.5"
            }
        }
    }
}
