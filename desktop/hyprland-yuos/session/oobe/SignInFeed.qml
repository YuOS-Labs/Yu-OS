pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls

// New notifications and media controls, just above the account so that the picture
// stays free. The newest ones are shown and the rest are counted.
Item {
    id: root

    required property SignInScene scene
    readonly property SignIn signIn: scene.signIn
    readonly property int cardHeight: scene.dp(62)
    readonly property int gap: scene.dp(8)
    readonly property int room: Math.min(3, Math.floor((height + gap) / (cardHeight + gap)) - (media.visible ? 1 : 0))
    readonly property int shown: Math.max(0, signIn.notifications.length > room ? room - 1 : signIn.notifications.length)

    Column {
        anchors.bottom: parent.bottom
        width: parent.width
        spacing: root.gap

        Label {
            visible: root.room > 0 && root.signIn.notifications.length > root.shown
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            text: root.signIn.tr("%1 more").arg(root.signIn.notifications.length - root.shown)
        }

        Repeater {
            model: root.signIn.notifications.slice(0, root.shown)

            Card {
                id: card
                required property var modelData

                picture: modelData.icon
                symbol: "bell"
                title: modelData.title
                detail: modelData.body || root.signIn.tr("Notification")
                time: answers.visible ? "" : root.signIn.clockText(new Date(modelData.time))

                Row {
                    id: answers
                    visible: card.modelData.actions?.length > 0
                    spacing: root.scene.dp(6)

                    Repeater {
                        model: card.modelData.actions

                        Answer {
                            required property var modelData
                            required property int index
                            filled: index === 0
                            text: modelData.text
                            onClicked: root.signIn.alarmAnswered(card.modelData.time, modelData.id)
                        }
                    }
                }
            }
        }

        Card {
            id: media
            readonly property var player: root.signIn.media
            visible: !!player && root.height >= root.cardHeight
            picture: player?.art ?? ""
            rounded: true
            symbol: "music"
            title: player?.title ?? ""
            detail: player?.artist ?? ""

            Row {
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
    }

    component Card: Item {
        id: face

        property string picture
        // A cover is a full square; an App icon has a shape of its own.
        property bool rounded: false
        property string symbol
        property string title
        property string detail
        property string time
        default property alias controls: side.data

        width: root.width
        height: root.cardHeight

        SignInGlass {
            anchors.fill: parent
            backdrop: root.scene.backdrop
            radius: root.scene.dp(18)
        }
        Image {
            id: source
            visible: status === Image.Ready && !face.rounded
            anchors.fill: art
            source: face.picture
            sourceSize: Qt.size(256, 256)
            fillMode: Image.PreserveAspectCrop
            asynchronous: true
        }
        Canvas {
            id: art
            x: root.scene.dp(12)
            anchors.verticalCenter: parent.verticalCenter
            width: root.scene.dp(38)
            height: width
            visible: face.rounded || source.status !== Image.Ready
            readonly property url cover: face.rounded && source.status === Image.Ready ? source.source : ""
            onCoverChanged: cover.toString() ? loadImage(cover) : requestPaint()
            onImageLoaded: requestPaint()
            onPaint: {
                const ctx = getContext("2d");
                ctx.reset();
                ctx.roundedRect(0, 0, width, height, root.scene.dp(9), root.scene.dp(9));
                ctx.clip();
                if (isImageLoaded(cover)) {
                    const scale = Math.max(width / source.implicitWidth, height / source.implicitHeight);
                    const wide = source.implicitWidth * scale, high = source.implicitHeight * scale;
                    ctx.drawImage(cover, (width - wide) / 2, (height - high) / 2, wide, high);
                } else {
                    ctx.fillStyle = Qt.alpha(root.scene.ink, 0.14);
                    ctx.fillRect(0, 0, width, height);
                }
            }

            SignInSymbol {
                visible: source.status !== Image.Ready
                anchors.centerIn: parent
                width: root.scene.dp(22)
                ink: root.scene.ink
                name: face.symbol
            }
        }
        Column {
            anchors.left: art.right
            anchors.leftMargin: root.scene.dp(11)
            anchors.right: side.left
            anchors.rightMargin: root.scene.dp(8)
            anchors.verticalCenter: parent.verticalCenter
            spacing: root.scene.dp(2)

            Label {
                width: parent.width
                font.weight: Font.DemiBold
                text: face.title
            }
            Label {
                visible: text !== ""
                width: parent.width
                font.pixelSize: root.scene.dp(13)
                text: face.detail
            }
        }
        Row {
            id: side
            anchors.right: parent.right
            anchors.rightMargin: root.scene.dp(12)
            anchors.verticalCenter: parent.verticalCenter
        }
        Label {
            anchors.right: parent.right
            anchors.rightMargin: root.scene.dp(14)
            y: root.scene.dp(12)
            color: root.scene.quiet
            font.pixelSize: root.scene.dp(12)
            text: face.time
        }
    }

    component Label: Text {
        color: root.scene.ink
        font.family: "Inter"
        font.pixelSize: root.scene.dp(14)
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }

    component Answer: Controls.AbstractButton {
        id: answer
        property bool filled
        leftPadding: root.scene.dp(13)
        rightPadding: leftPadding
        height: root.scene.dp(32)
        focusPolicy: Qt.NoFocus
        background: Rectangle {
            radius: height / 2
            color: Qt.alpha(root.scene.ink, (answer.filled ? 0.9 : 0.16) + (answer.hovered ? 0.1 : 0))
        }
        contentItem: Label {
            verticalAlignment: Text.AlignVCenter
            font.pixelSize: root.scene.dp(13)
            font.weight: Font.DemiBold
            color: answer.filled ? root.scene.paper : root.scene.ink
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
            color: Qt.alpha(root.scene.ink, control.hovered ? 0.16 : 0)
        }
        contentItem: Item {
            SignInSymbol {
                anchors.centerIn: parent
                width: root.scene.dp(20)
                ink: root.scene.ink
                name: control.name
                markup: `<path fill="${ink}" stroke-width="${name === "pause" ? 3.6 : 1.7}" d="${paths[name]}"/>`
            }
        }
    }
}
