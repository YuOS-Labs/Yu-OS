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
    property bool overFullscreen
    property real stackOffset: 0
    default property alias content: content.data
    readonly property alias hovered: hover.hovered

    readonly property bool opened: shown && bar.screen?.name === Quiet.primaryDisplayName && menu.page === ""
        && (overFullscreen || !bar.hasFullscreen)
    readonly property bool fromBottom: Quiet.barPosition === "bottom" || Quiet.barVertical
    readonly property int slideDistance: 4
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
        top: root.fromBottom ? 0 : root.menu.barOffset + 6 - root.slideDistance + root.stackOffset
        bottom: !root.fromBottom ? 0 : (Quiet.barVertical ? 8 : root.menu.barOffset + 6) - root.slideDistance + root.stackOffset
        left: Quiet.barPosition === "left" ? root.menu.barOffset + 6 : 0
        right: Quiet.barPosition === "right" ? root.menu.barOffset + 6 : root.menu.capsuleRightMargin
    }
    exclusiveZone: 0
    implicitWidth: 348
    implicitHeight: panelHeight + slideDistance
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        item: root.reveal > 0.08 ? surface : null
        radius: surface.radius
    }

    mask: Region {
        item: root.opened ? surface : null
    }

    Behavior on reveal {
        Anim { type: Anim.FastEffects }
    }

    QuietSurface {
        id: surface

        width: parent.width
        height: parent.height - root.slideDistance
        y: root.slideDistance * (root.fromBottom ? 1 - root.reveal : root.reveal)
        opacity: root.reveal
        radius: 14
        border.color: Quiet.barPalette.light
            ? Qt.rgba(0, 0, 0, 0.09)
            : Qt.rgba(1, 1, 1, 0.18)
        gradient: Gradient {
            GradientStop { position: 0; color: Quiet.menuSurfaceTop }
            GradientStop { position: 1; color: Quiet.menuSurfaceBottom }
        }

        HoverHandler {
            id: hover
        }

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
