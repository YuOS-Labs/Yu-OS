pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

// The names and windows of Dock icons, beside the Dock.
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

    name: "drawers"
    visible: tip.visible
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    // Stay inside the panel's exclusive zone, whichever edge it is on.
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(tip.x)
        y: Math.round(tip.y)
        width: tip.opacity > 0.08 ? Math.round(tip.width) : 0
        height: tip.opacity > 0.08 ? Math.round(tip.height) : 0
        radius: Math.round(tip.radius)
    }

    // Fixed bounds avoid updating the compositor's input region on every animation frame.
    mask: Region {
        x: tip.goal.x
        y: tip.goal.y
        width: tip.previewing ? tip.goal.width : 0
        height: tip.previewing ? tip.goal.height : 0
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
        dockEdge: root.topBar.overlap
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
