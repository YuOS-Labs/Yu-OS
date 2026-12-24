import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

// A panel where QuietMenu opens and in its style. It never takes the keyboard, and steps
// aside while the menu or a fullscreen window is open.
StyledWindow {
    id: root

    required property StyledWindow bar
    required property QuietMenu menu
    property bool shown
    default property alias content: content.data

    readonly property bool opened: shown && bar.screen?.name === Quiet.primaryDisplayName && menu.page === ""
        && !bar.hasFullscreen
    readonly property bool fromBottom: Quiet.barPosition === "bottom" || Quiet.barVertical
    // Around the panel, for its shadow.
    readonly property int room: 40
    readonly property real panelHeight: content.implicitHeight + 28
    property real reveal: opened ? 1 : 0

    name: "yuos-top-menu"
    visible: opened || reveal > 0
    anchors {
        top: !root.fromBottom
        bottom: root.fromBottom
        left: Quiet.barPosition === "left"
        right: Quiet.barPosition !== "left"
    }
    margins {
        top: root.menu.barOffset + root.menu.gap - root.room
        bottom: (Quiet.barVertical ? 0 : root.menu.barOffset) + root.menu.gap - root.room
        left: root.menu.barOffset + root.menu.gap - root.room
        right: (Quiet.barPosition === "right" ? root.menu.barOffset + root.menu.gap : root.menu.capsuleRightMargin) - root.room
    }
    exclusiveZone: 0
    implicitWidth: 348 + 2 * room
    implicitHeight: Math.max(panelHeight, tall.value) + 2 * room
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: surface.x
        y: surface.y + slide.y
        width: root.reveal > 0.08 ? surface.width : 0
        height: root.reveal > 0.08 ? surface.height : 0
        radius: surface.radius
    }

    mask: Region {
        item: root.opened ? surface : null
    }

    Behavior on reveal {
        NumberAnimation {
            duration: Motion.ms(root.opened ? 160 : 120)
            easing.type: Easing.OutCubic
        }
    }

    Spring {
        id: tall

        target: root.panelHeight
        stiffness: 320
        damping: 32
        animated: root.reveal === 1
    }

    Spring {
        id: enter

        target: root.opened ? 1 : 0
        stiffness: 340
        damping: 30
        precision: 0.002
    }

    Glass {
        id: surface

        x: root.room
        y: root.fromBottom ? root.height - root.room - height : root.room
        width: root.width - 2 * root.room
        height: tall.value
        opacity: root.reveal
        transform: Translate {
            id: slide

            y: (1 - enter.value) * (root.fromBottom ? 18 : -18)
        }

        Item {
            anchors.fill: parent
            clip: tall.running

            ColumnLayout {
                id: content

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: 14
                spacing: 8
            }
        }
    }
}
