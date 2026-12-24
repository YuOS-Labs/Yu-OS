import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import Caelestia.Config
import qs.components
import qs.services

// A question the system asks in the middle of the screen in use. What it shows has to outlast
// `shown`, because it fades out.
StyledWindow {
    id: root

    property bool shown: false
    // Darkens what lies behind and keeps the pointer from it.
    property bool dims: false
    // Off, typing goes on in the App in front until the prompt is clicked.
    property bool takesKeys: true
    property int cardWidth: 300
    property url picture
    // A line drawing in the corner of the picture.
    property string badge
    property color badgeColor: Quiet.accent
    property string title
    property string message
    default property alias content: extra.data

    readonly property int panelWidth: Math.min(Math.round(cardWidth * Math.max(1, GlobalConfig.appearance.font.scale)), width - 48)
    readonly property int panelHeight: Math.min(body.implicitHeight + 40, height - 96)
    property real reveal: shown ? 1 : 0

    signal accepted
    signal rejected

    function shake(): void {
        if (Motion.reduced)
            return;
        sway.velocity = 460;
        sway.running = true;
    }

    visible: shown || reveal > 0
    onShownChanged: {
        if (!shown)
            return;
        screen = Screens.screens.find(s => Hypr.monitorFor(s)?.focused)
            ?? Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
        keys.forceActiveFocus();
    }
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.exclusionMode: ExclusionMode.Ignore
    WlrLayershell.keyboardFocus: !shown ? WlrKeyboardFocus.None : takesKeys ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand

    BackgroundEffect.blurRegion: Region {
        x: Math.round(card.x + card.width * (1 - card.scale) / 2)
        y: Math.round(card.y + card.height * (1 - card.scale) / 2)
        width: root.reveal > 0.08 ? Math.round(card.width * card.scale) : 0
        height: root.reveal > 0.08 ? Math.round(card.height * card.scale) : 0
        radius: card.radius
    }

    mask: Region {
        x: root.dims ? 0 : (root.width - root.panelWidth) / 2
        y: root.dims ? 0 : (root.height - root.panelHeight) / 2
        width: !root.shown ? 0 : root.dims ? root.width : root.panelWidth
        height: !root.shown ? 0 : root.dims ? root.height : root.panelHeight
    }

    Behavior on reveal {
        NumberAnimation {
            duration: Motion.ms(130)
            easing.type: Easing.OutCubic
        }
    }

    Spring {
        id: grow

        target: root.shown ? 1 : 0
        stiffness: 420
        damping: 30
        precision: 0.002
    }

    Spring {
        id: tall

        target: root.panelHeight
        stiffness: 340
        damping: 32
        animated: root.reveal === 1
    }

    Spring {
        id: sway

        stiffness: 900
        damping: 15
    }

    Rectangle {
        anchors.fill: parent
        visible: root.dims
        opacity: root.reveal
        color: Quiet.light ? "#3d0a1222" : "#80000000"

        MouseArea {
            anchors.fill: parent
        }
    }

    Item {
        id: keys

        focus: true
        Keys.onReturnPressed: root.accepted()
        Keys.onEnterPressed: root.accepted()
        Keys.onEscapePressed: root.rejected()
    }

    Glass {
        id: card

        x: Math.round((root.width - width) / 2) + sway.value
        y: Math.round((root.height - height) / 2)
        width: root.panelWidth
        height: tall.value
        opacity: root.reveal
        scale: 0.92 + 0.08 * grow.value

        MouseArea {
            anchors.fill: parent
        }

        Item {
            anchors.fill: parent
            clip: tall.running

            ColumnLayout {
                id: body

                x: 20
                y: 20
                width: parent.width - 40
                height: Math.min(implicitHeight, root.height - 136)
                spacing: 0

                Item {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.bottomMargin: 12
                    visible: `${root.picture}` !== ""
                    implicitWidth: 56
                    implicitHeight: 56

                    Image {
                        anchors.fill: parent
                        anchors.margins: 2
                        source: root.picture
                        sourceSize: Qt.size(128, 128)
                        fillMode: Image.PreserveAspectFit
                    }

                    Rectangle {
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        visible: root.badge !== ""
                        width: 22
                        height: 22
                        radius: 11
                        color: root.badgeColor
                        border.width: 1.5
                        border.color: Quiet.light ? "#ffffff" : "#24262d"

                        ControlIcon {
                            anchors.centerIn: parent
                            size: 12
                            weight: 2
                            color: "#ffffff"
                            drawing: root.badge
                        }
                    }
                }

                Text {
                    Layout.fillWidth: true
                    text: root.title
                    textFormat: Text.PlainText
                    color: Quiet.ink
                    font.pixelSize: Math.round(15 * GlobalConfig.appearance.font.scale)
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }

                Text {
                    Layout.fillWidth: true
                    Layout.topMargin: 6
                    visible: text !== ""
                    text: root.message
                    textFormat: Text.PlainText
                    color: Quiet.dim
                    font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                    lineHeight: 1.2
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }

                ColumnLayout {
                    id: extra

                    Layout.fillWidth: true
                    Layout.topMargin: 16
                    spacing: 10
                }
            }
        }
    }
}
