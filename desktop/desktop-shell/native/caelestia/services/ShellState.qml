pragma Singleton

import QtQuick
import Quickshell
import Caelestia
import qs.components
import qs.services

Singleton {
    id: root

    property ShellRoot shellRoot
    signal osdRequested(string kind)
    // While the Agent works on the desktop: { hint }, with the keys it presses.
    property var agentWork: null
    signal agentReturned()
    signal screenshotRequested()
    signal launchpadToggleRequested()
    signal widgetGalleryRequested(string source)
    signal launchpadCloseRequested()
    signal missionControlCloseRequested()

    readonly property var ungrantedOptionalNeeds: {
        const raw = Quickshell.env("YUOS_APP_OPTIONAL_NEEDS_UNGRANTED_JSON");
        try {
            const indexes = JSON.parse(raw);
            return Array.isArray(indexes) && indexes.every(i => Number.isInteger(i) && i >= 0)
                ? indexes : null;
        } catch (_error) {
            return null;
        }
    }

    // These indexes follow desktop.optional_needs in the signed Shell manifest.
    readonly property bool observeAudio: true
    readonly property bool controlOutput: true
    readonly property bool controlInput: true
    readonly property bool routeAudio: true
    readonly property bool observeBrightness: true
    readonly property bool controlBrightness: true

    function hasOptionalNeed(index: int): bool {
        return root.ungrantedOptionalNeeds !== null && !root.ungrantedOptionalNeeds.includes(index);
    }

    function componentsFor(screen: ShellScreen): Components {
        for (const c of components.instances)
            if (c.modelData === screen)
                return c;
        return null;
    }

    function componentsForActive(): Components {
        const mon = Hypr.focusedMonitor;
        for (const c of components.instances)
            if (Hypr.monitorFor(c.modelData) === mon)
                return c;
        return null;
    }

    Variants {
        id: components

        model: Screens.screens

        Components {}
    }

    component Components: QtObject {
        required property ShellScreen modelData

        property var background
        property var rootWindow
        property var bar

        function find(name: string, rootItem: Item): var {
            return CUtils.findChild(rootItem ?? rootWindow?.contentItem, name);
        }

        function findAll(name: string, rootItem: Item): var {
            return CUtils.findChildren(rootItem ?? rootWindow?.contentItem, name);
        }

        function findMatching(pattern: string, rootItem: Item): var {
            return CUtils.findChildrenMatching(rootItem ?? rootWindow?.contentItem, pattern);
        }
    }

    component ComponentRef: QtObject {
        required property ShellScreen screen
        required property string slot
        required property var component

        readonly property QtObject target: ShellState.componentsFor(screen)

        onTargetChanged: {
            if (target)
                target[slot] = component;
        }
        Component.onDestruction: {
            if (target && target[slot] === component)
                target[slot] = null;
        }
    }
}
