import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.components
import qs.services

// A piece of glass in the middle of the screen. What it shows has to outlast `shown`, because
// it fades out.
StyledWindow {
    id: root

    property bool shown: false
    // Darkens what lies behind.
    property bool dims: false
    // Keeps the pointer from what lies behind.
    property bool modal: dims
    // Off, typing goes on in the App in front until the glass is clicked.
    property bool takesKeys: true
    property int panelWidth
    property int panelHeight
    default property alias content: inner.data
    property real reveal: shown ? 1 : 0

    signal accepted
    signal rejected
    signal pressedOutside

    function shake(): void {
        if (Motion.reduced)
            return;
        sway.velocity = 460;
        sway.running = true;
    }

    visible: shown || reveal > 0
    onShownChanged: {
        if (shown)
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
        x: root.modal ? 0 : (root.width - root.panelWidth) / 2
        y: root.modal ? 0 : (root.height - root.panelHeight) / 2
        width: !root.shown ? 0 : root.modal ? root.width : root.panelWidth
        height: !root.shown ? 0 : root.modal ? root.height : root.panelHeight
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
        id: wide

        target: root.panelWidth
        stiffness: 340
        damping: 32
        animated: root.reveal === 1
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
        opacity: root.reveal
        color: !root.dims ? "transparent" : Quiet.light ? "#3d0a1222" : "#80000000"

        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
            onPressed: root.pressedOutside()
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
        width: wide.value
        height: tall.value
        opacity: root.reveal
        scale: 0.92 + 0.08 * grow.value

        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
            onWheel: wheel => wheel.accepted = true
        }

        Item {
            id: inner

            anchors.fill: parent
            clip: wide.running || tall.running
        }
    }
}
