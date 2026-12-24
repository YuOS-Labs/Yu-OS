pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls

// Media controls and new notifications, above the account as far as they fit.
// They stand on the wallpaper itself, so it stays visible behind them.
Item {
    id: root

    required property SignInScene scene
    readonly property SignIn signIn: scene.signIn
    readonly property int cardHeight: scene.dp(58)
    readonly property int gap: scene.dp(8)
    readonly property color hover: Qt.alpha(scene.ink, 0.18)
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
                color: "transparent"

                Symbol {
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
                    anchors.right: answers.visible ? answers.left : at.left
                    title: card.modelData.app
                    detail: card.modelData.text || root.signIn.tr("Notification")
                }
                Row {
                    id: answers
                    visible: card.modelData.actions?.length > 0
                    anchors.right: parent.right
                    anchors.rightMargin: root.scene.dp(10)
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: root.scene.dp(6)

                    Repeater {
                        model: card.modelData.actions

                        Answer {
                            required property var modelData
                            text: modelData.text
                            onClicked: root.signIn.alarmAnswered(card.modelData.time, modelData.id)
                        }
                    }
                }
                Label {
                    id: at
                    visible: !answers.visible
                    anchors.right: parent.right
                    anchors.rightMargin: root.scene.dp(14)
                    y: root.scene.dp(11)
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

    component Card: Item {
        width: root.width
        height: root.cardHeight
    }

    component Label: Text {
        id: label
        color: root.scene.ink
        font.family: "Inter"
        font.pixelSize: root.scene.dp(14)
        font.weight: Font.Medium
        textFormat: Text.PlainText
        elide: Text.ElideRight

        // The lock screen draws on the CPU, which cannot blur: faint copies make the shadow.
        Repeater {
            model: 24

            Text {
                required property int index
                readonly property int ring: Math.floor(index / 8)
                readonly property real reach: root.scene.unit * (1 + ring * 1.3)
                readonly property real angle: index * Math.PI / 4 + ring * Math.PI / 8
                z: -1
                x: reach * Math.cos(angle)
                y: reach * Math.sin(angle)
                width: label.width
                height: label.height
                text: label.text
                font: label.font
                color: Qt.alpha(root.scene.light ? "white" : "black", [0.3, 0.12, 0.06][ring])
                textFormat: label.textFormat
                elide: label.elide
                horizontalAlignment: label.horizontalAlignment
                verticalAlignment: label.verticalAlignment
            }
        }
    }

    component Symbol: SignInSymbol {
        readonly property string shape: `<path d="${paths[name]}"/>`
        ink: root.scene.ink
        markup: `<g stroke="${root.scene.light ? "white" : "black"}" stroke-opacity="0.22"><g stroke-width="5">${shape}</g>`
            + `<g stroke-width="3">${shape}</g></g>${shape}`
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
            font.pixelSize: root.scene.dp(13)
        }
    }

    component Answer: Controls.AbstractButton {
        id: answer
        leftPadding: root.scene.dp(12)
        rightPadding: leftPadding
        height: root.scene.dp(32)
        focusPolicy: Qt.NoFocus
        background: Rectangle {
            radius: height / 2
            color: answer.hovered ? root.hover : "transparent"
            border.color: root.scene.ink
        }
        contentItem: Label {
            verticalAlignment: Text.AlignVCenter
            text: answer.text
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
            color: control.hovered ? root.hover : "transparent"
        }
        contentItem: Item {
            Symbol {
                anchors.centerIn: parent
                width: root.scene.dp(20)
                name: control.name
            }
        }
    }
}
