pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import Quickshell.Widgets
import Caelestia.I18n
import qs.services

Face {
    id: root

    readonly property var player: Players.active
    readonly property string art: Players.getArtUrl(player)

    Timer {
        interval: 1000
        repeat: true
        running: root.wide && Boolean(root.player?.isPlaying)
        onTriggered: root.player.positionChanged()
    }

    ClippingRectangle {
        anchors.fill: parent
        radius: root.radius
        color: "#5a3fb8"

        Rectangle {
            anchors.fill: parent
            gradient: Gradient {
                GradientStop {
                    position: 0
                    color: "#ff7a7a"
                }
                GradientStop {
                    position: 1
                    color: "#6a4be0"
                }
            }
        }

        Symbol {
            visible: cover.status !== Image.Ready && !root.wide
            anchors.horizontalCenter: parent.horizontalCenter
            y: 34
            text: "music_note"
            size: 60
            color: Qt.rgba(1, 1, 1, 0.9)
        }

        Image {
            id: cover

            anchors.fill: parent
            visible: !root.wide
            source: root.art
            sourceSize: Qt.size(720, 720)
            fillMode: Image.PreserveAspectCrop
            asynchronous: true
        }

        MultiEffect {
            visible: root.wide && cover.status === Image.Ready
            anchors.fill: parent
            source: cover
            autoPaddingEnabled: false
            blurEnabled: true
            blur: 1
            blurMax: 64
            brightness: -0.22
            saturation: 0.2
        }

        Rectangle {
            visible: root.wide && cover.status === Image.Ready
            anchors.fill: parent
            color: Qt.rgba(0, 0, 0, 0.34)
        }

        Rectangle {
            visible: !root.wide
            anchors.bottom: parent.bottom
            width: parent.width
            height: parent.height * 0.66
            gradient: Gradient {
                GradientStop {
                    position: 0
                    color: "transparent"
                }
                GradientStop {
                    position: 1
                    color: Qt.rgba(0, 0, 0, 0.72)
                }
            }
        }
    }

    ClippingRectangle {
        id: sleeve

        visible: root.wide
        x: root.pad
        y: root.pad
        width: 148
        height: 148
        radius: 14
        color: Qt.rgba(1, 1, 1, 0.16)

        Symbol {
            anchors.centerIn: parent
            text: "music_note"
            size: 64
            color: Qt.rgba(1, 1, 1, 0.9)
        }

        Image {
            anchors.fill: parent
            source: root.wide ? root.art : ""
            sourceSize: Qt.size(420, 420)
            fillMode: Image.PreserveAspectCrop
            asynchronous: true
        }
    }

    Column {
        x: root.wide ? 172 : root.pad
        y: root.wide ? root.pad : root.height - height - 11
        width: root.width - x - root.pad - (root.wide || !root.player ? 0 : 40)
        spacing: 2

        Text {
            width: parent.width
            text: root.player?.trackTitle || (root.player ? Players.getIdentity(root.player) : Tr.tr("Nothing playing"))
            color: "#ffffff"
            font.pixelSize: root.wide ? 17 : 14
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            maximumLineCount: root.wide ? 2 : 1
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
        }

        Text {
            visible: text.length > 0
            width: parent.width
            text: root.player?.trackArtist ?? ""
            color: Qt.rgba(1, 1, 1, 0.78)
            font.pixelSize: root.wide ? 13 : 12
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }

    Control {
        visible: !root.wide && root.player !== null
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: root.pad - 2
        icon: root.player?.isPlaying ? "pause" : "play_arrow"
        onTriggered: Players.playPause()
    }

    Rectangle {
        visible: root.wide && (root.player?.length ?? 0) > 0
        x: 172
        y: 98
        width: root.width - x - root.pad
        height: 4
        radius: 2
        color: Qt.rgba(1, 1, 1, 0.26)

        Rectangle {
            width: parent.width * Math.min(1, (root.player?.position ?? 0) / Math.max(1, root.player?.length ?? 1))
            height: 4
            radius: 2
            color: "#ffffff"
        }
    }

    Row {
        visible: root.wide && root.player !== null
        x: 172 + (root.width - 172 - root.pad - width) / 2
        y: 114
        spacing: 16

        Control {
            anchors.verticalCenter: parent.verticalCenter
            icon: "skip_previous"
            onTriggered: Players.previous()
        }

        Control {
            span: 46
            icon: root.player?.isPlaying ? "pause" : "play_arrow"
            onTriggered: Players.playPause()
        }

        Control {
            anchors.verticalCenter: parent.verticalCenter
            icon: "skip_next"
            onTriggered: Players.next()
        }
    }

    component Control: Rectangle {
        id: control

        property string icon
        property int span: 36

        signal triggered

        width: span
        height: span
        radius: span / 2
        color: Qt.rgba(1, 1, 1, controlMouse.containsMouse ? 0.34 : 0.2)

        Symbol {
            anchors.centerIn: parent
            text: control.icon
            size: Math.round(control.span * 0.62)
            color: "#ffffff"
        }

        MouseArea {
            id: controlMouse

            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: control.triggered()
        }
    }
}
