pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

// What appears beside the Dock and goes again by itself.
StyledWindow {
    id: root

    required property StyledWindow topBar
    property var menu: null
    readonly property bool inUse: {
        for (const s of Screens.screens) {
            if (Hypr.monitorFor(s)?.focused)
                return root.screen === s;
        }
        return root.screen?.name === Quiet.primaryDisplayName;
    }
    // A Dock that hides itself reserves no room, so this window lies under it.
    readonly property real dockEdge: Quiet.barAutoHide || topBar.hasFullscreen ? topBar.outerExtent * topBar.slideProgress : 0

    name: "drawers"
    visible: tip.visible || island.active
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    // Stay inside the panel's exclusive zone, whichever edge it is on.
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0
    // A film in fullscreen covers everything below this layer, and its volume changes too.
    WlrLayershell.layer: topBar.hasFullscreen ? WlrLayer.Overlay : WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(tip.x)
        y: Math.round(tip.y)
        width: tip.opacity > 0.08 ? Math.round(tip.width) : 0
        height: tip.opacity > 0.08 ? Math.round(tip.height) : 0
        radius: Math.round(tip.radius)

        Region {
            x: Math.round(island.glass.x)
            y: Math.round(island.glass.parent.y + island.glass.y)
            width: island.active ? Math.round(island.glass.width) : 0
            height: island.active ? Math.round(island.glass.height) : 0
            radius: Math.round(island.glass.radius)
        }
    }

    // Fixed bounds avoid updating the compositor's input region on every animation frame.
    mask: Region {
        x: tip.goal.x
        y: tip.goal.y
        width: tip.previewing ? tip.goal.width : 0
        height: tip.previewing ? tip.goal.height : 0

        Region {
            x: island.rest.x
            y: island.rest.y
            width: island.shown ? island.rest.width : 0
            height: island.shown ? island.rest.height : 0
        }
    }

    Connections {
        target: Quiet
        function onNearbyAttentionRequested(): void {
            if (root.inUse && root.menu)
                root.menu.page = "nearby";
        }
    }

    DockTip {
        id: tip

        bar: root.topBar
        dockEdge: root.dockEdge
    }

    LiveIsland {
        id: island

        anchors.fill: parent
        bar: root.topBar
        dockEdge: root.dockEdge
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "rootWindow"
        component: root
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "bar"
        component: root.topBar
    }
}
