pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Caelestia.Config
import qs.components
import qs.services

Item {
    id: root

    required property ShellScreen screen
    required property ScreenState screenState

    property string activeKind: "volume"
    property bool hovered: false
    readonly property Brightness.Monitor monitor: Brightness.getMonitorForScreen(root.screen)
    readonly property bool shouldBeActive: screenState.osd && Config.osd.enabled
    property real reveal: shouldBeActive ? 1 : 0

    function show(kind: string): void {
        if (kind)
            activeKind = kind;
        screenState.osd = true;
        timer.restart();
    }

    visible: reveal > 0
    opacity: reveal
    implicitWidth: content.implicitWidth
    implicitHeight: content.implicitHeight

    transform: Translate {
        y: (Quiet.barPosition === "bottom" ? -8 : 8) * (1 - root.reveal)
    }

    Behavior on reveal {
        Anim {
            type: Anim.FastEffects
        }
    }

    Connections {
        function onOsdRequested(kind: string): void {
            if (!Hypr.focusedMonitor || Hypr.monitorFor(root.screen) === Hypr.focusedMonitor)
                root.show(kind);
        }

        target: ShellState
    }

    Connections {
        function onMutedChanged(): void {
            if (Audio.ready)
                root.show("volume");
        }

        function onVolumeChanged(): void {
            if (Audio.ready)
                root.show("volume");
        }

        function onSourceMutedChanged(): void {
            if (Audio.ready)
                root.show("mic");
        }

        function onSourceVolumeChanged(): void {
            if (Audio.ready)
                root.show("mic");
        }

        target: Audio
    }

    Connections {
        function onBrightnessChanged(): void {
            if (Brightness.ready)
                root.show("brightness");
        }

        target: root.monitor
    }

    Timer {
        id: timer

        interval: root.activeKind === "im" ? 900 : root.Config.osd.hideDelay
        onTriggered: {
            if (!root.hovered)
                root.screenState.osd = false;
        }
    }

    Loader {
        id: content

        anchors.centerIn: parent
        active: root.shouldBeActive || root.visible

        sourceComponent: Content {
            id: osdContent

            monitor: root.monitor
            kind: root.activeKind
            onInteractingChanged: {
                root.hovered = osdContent.interacting;
                if (osdContent.interacting)
                    timer.stop();
                else if (root.screenState.osd)
                    timer.restart();
            }
        }
    }
}
