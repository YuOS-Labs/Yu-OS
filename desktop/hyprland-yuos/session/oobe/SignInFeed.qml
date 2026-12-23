pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls

// Media controls and new notifications, above the account as far as they fit.
Item {
    id: root

    required property SignInScene scene
    readonly property SignIn signIn: scene.signIn
    readonly property int cardHeight: scene.dp(58)
    readonly property int gap: scene.dp(8)
    readonly property int room: Math.min(5, Math.floor((height + gap) / (cardHeight + gap))) - (media.visible ? 1 : 0)
    readonly property int shown: Math.max(0, signIn.notifications.length > room ? room - 1 : signIn.notifications.length)

    Column {
        anchors.bottom: parent.bottom
        width: parent.width
        spacing: root.gap

        Card {
            id: media
            readonly property var player: root.signIn.media
            visible: !!player && root.height >= root.cardHeight

            Rectangle {
                id: cover
                x: root.scene.dp(9)
                anchors.verticalCenter: parent.verticalCenter
                width: root.scene.dp(40)
                height: width
                color: "#24ffffff"

                SignInSymbol {
                    anchors.centerIn: parent
                    width: root.scene.dp(22)
                    name: "music"
                }
                Image {
                    anchors.fill: parent
                    source: media.player?.art ?? ""
                    sourceSize.width: 256
                    fillMode: Image.PreserveAspectCrop
                    asynchronous: true
                }
            }
            Labels {
                anchors.left: cover.right
                anchors.right: controls.left
                title: media.player?.title ?? ""
                detail: media.player?.artist ?? ""
            }
            Row {
                id: controls
                anchors.right: parent.right
                anchors.rightMargin: root.scene.dp(8)
                anchors.verticalCenter: parent.verticalCenter

                Control {
                    name: "previous"
                    enabled: !!media.player?.previous
                    Accessible.name: root.signIn.tr("Previous")
                }
                Control {
                    name: media.player?.playing ? "pause" : "play"
                    command: "play-pause"
                    Accessible.name: media.player?.playing ? root.signIn.tr("Pause") : root.signIn.tr("Play")
                }
                Control {
                    name: "next"
                    enabled: !!media.player?.next
                    Accessible.name: root.signIn.tr("Next")
                }
            }
        }

        Repeater {
            model: root.signIn.notifications.slice(0, root.shown)

            Card {
                id: card
                required property var modelData

                Labels {
                    anchors.left: parent.left
                    anchors.right: at.left
                    title: card.modelData.app
                    detail: card.modelData.text || root.signIn.tr("Notification")
                }
                Label {
                    id: at
                    anchors.right: parent.right
                    anchors.rightMargin: root.scene.dp(14)
                    y: root.scene.dp(11)
                    color: "#b8c5d3"
                    font.pixelSize: root.scene.dp(12)
                    text: root.signIn.clockText(new Date(card.modelData.time))
                }
            }
        }

        Label {
            visible: root.room > 0 && root.signIn.notifications.length > root.shown
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            color: root.scene.quiet
            text: root.signIn.tr("%1 more").arg(root.signIn.notifications.length - root.shown)
        }
    }

    component Card: Rectangle {
        width: root.width
        height: root.cardHeight
        radius: root.scene.dp(14)
        color: "#c4151c26"
        border.color: "#33ffffff"
    }

    component Label: Text {
        color: "#f4f8ff"
        font.family: "Inter"
        font.pixelSize: root.scene.dp(14)
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }

    component Labels: Column {
        property alias title: heading.text
        property alias detail: line.text
        anchors.leftMargin: root.scene.dp(14)
        anchors.rightMargin: root.scene.dp(10)
        anchors.verticalCenter: parent.verticalCenter
        spacing: root.scene.dp(2)

        Label {
            id: heading
            width: parent.width
            font.weight: Font.DemiBold
        }
        Label {
            id: line
            visible: text !== ""
            width: parent.width
            color: "#d7e3ef"
            font.pixelSize: root.scene.dp(13)
        }
    }

    component Control: Controls.AbstractButton {
        id: control
        property string name
        property string command: name
        width: root.scene.dp(34)
        height: width
        focusPolicy: Qt.NoFocus
        opacity: enabled ? 1 : 0.35
        onClicked: root.signIn.mediaRequested(command)
        background: Rectangle {
            radius: width / 2
            color: control.hovered ? "#24ffffff" : "transparent"
        }
        contentItem: Item {
            SignInSymbol {
                anchors.centerIn: parent
                width: root.scene.dp(20)
                name: control.name
            }
        }
    }
}
