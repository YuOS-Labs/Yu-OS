import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.components.containers
import qs.services

// LiveIsland in a window of its own: the compositor leaves it out of the Agent's pictures, where
// it would cover what the Agent looks at.
StyledWindow {
    id: root

    required property StyledWindow topBar

    name: "yuos-island"
    visible: island.active
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0
    // A film in fullscreen covers everything below this layer, and its volume changes too.
    WlrLayershell.layer: topBar.hasFullscreen ? WlrLayer.Overlay : WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(island.glass.x)
        y: Math.round(island.glass.parent.y + island.glass.y)
        width: island.active ? Math.round(island.glass.width) : 0
        height: island.active ? Math.round(island.glass.height) : 0
        radius: Math.round(island.glass.radius)
    }

    // Fixed bounds avoid updating the compositor's input region on every animation frame.
    mask: Region {
        // While the Agent works it may have to click what is below.
        readonly property bool solid: island.shown && island.entry.kind !== "agent"

        x: island.rest.x
        y: island.rest.y
        width: solid ? island.rest.width : 0
        height: solid ? island.rest.height : 0
    }

    LiveIsland {
        id: island

        anchors.fill: parent
        bar: root.topBar
        dockEdge: root.topBar.overlap
    }
}
