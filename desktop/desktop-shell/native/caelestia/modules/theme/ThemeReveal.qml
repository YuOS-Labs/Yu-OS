pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.components.containers
import qs.services

// Changes the desktop between light and dark behind a picture of how it looked. Once everything
// below has its new colours, the picture opens in a circle from the pointer.
//
// Settings announces a change in the file `theme-switch` and makes it a moment later, so that
// the picture still shows every App in its old colours.
Scope {
    id: root

    property bool holding: false
    property bool opening: false
    // Where the pointer is, across all screens.
    property point from
    property int pictures: 0
    // The Apps or the palette have changed below the picture.
    property bool changed: false
    // Preferences are read after the start, which is no change.
    property bool settled: false

    function hold(): void {
        if (Motion.reduced || opening || !settled) {
            Quiet.shownPreset = Quiet.themePreset;
            return;
        }
        limit.restart();
        if (holding)
            return;
        pictures = 0;
        changed = false;
        holding = true;
        cursor.connected = true;
    }

    function proceed(): void {
        if (!changed || pictures === 0 || pictures < windows.instances.length)
            return;
        Quiet.shownPreset = Quiet.themePreset;
        ready.restart();
    }

    // Light by day and dark by night, while the appearance in Settings is automatic.
    function follow(): void {
        if (automatic.text().trim() !== "true")
            return;
        const minutes = date => date.getHours() * 60 + date.getMinutes();
        const now = minutes(new Date());
        const sunrise = Weather.cc ? minutes(new Date(Weather.cc.sunrise)) : 7 * 60;
        const sunset = Weather.cc ? minutes(new Date(Weather.cc.sunset)) : 19 * 60;
        turn.night = now < sunrise || now >= sunset;
        if (dark.text().trim() === String(turn.night))
            return;
        hold();
        turn.restart();
    }

    onChangedChanged: proceed()
    onPicturesChanged: proceed()
    Component.onCompleted: Quiet.shownPreset = Quiet.themePreset

    Connections {
        target: Quiet
        function onThemePresetChanged(): void {
            root.hold();
            root.changed = root.holding;
        }
    }

    Timer {
        interval: 3000
        running: true
        onTriggered: root.settled = true
    }

    Timer {
        interval: 60000
        running: true
        repeat: true
        onTriggered: root.follow()
    }

    // The picture is taken first.
    Timer {
        id: turn

        property bool night

        interval: 150
        onTriggered: dark.setText(String(night))
    }

    // Apps repaint in a few frames.
    Timer {
        id: ready

        interval: 90
        onTriggered: {
            limit.stop();
            root.opening = true;
        }
    }

    // Nothing follows an announcement when Settings changes its mind, or a picture never comes.
    Timer {
        id: limit

        interval: 700
        onTriggered: {
            Quiet.shownPreset = Quiet.themePreset;
            root.opening = true;
        }
    }

    FileView {
        path: Quickshell.env("YUOS_DATA_DIR") ? `${Quickshell.env("YUOS_DATA_DIR")}/theme-switch` : ""
        watchChanges: true
        printErrors: false
        onFileChanged: root.hold()
    }

    FileView {
        id: dark

        path: `${Quickshell.env("HOME")}/.config/cosmic/com.yuos.Theme.Mode/v1/is_dark`
        watchChanges: true
        blockLoading: true
        printErrors: false
        onFileChanged: {
            reload();
            root.changed = root.holding;
        }
    }

    FileView {
        id: automatic

        path: `${Quickshell.env("HOME")}/.config/cosmic/com.yuos.Theme.Mode/v1/auto_switch`
        watchChanges: true
        blockLoading: true
        printErrors: false
        onFileChanged: {
            reload();
            root.follow();
        }
    }

    Socket {
        id: cursor

        path: `${Quickshell.env("XDG_RUNTIME_DIR")}/hypr/${Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")}/.socket.sock`
        onConnectedChanged: {
            if (connected) {
                write("cursorpos");
                flush();
            }
        }
        parser: SplitParser {
            splitMarker: ""
            onRead: reply => {
                const [x, y] = reply.split(",").map(Number);
                if (isFinite(x) && isFinite(y))
                    root.from = Qt.point(x, y);
            }
        }
    }

    Variants {
        id: windows

        model: root.holding ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData
            readonly property point from: Qt.point(root.from.x - modelData.x, root.from.y - modelData.y)
            readonly property real reach: Math.hypot(Math.max(Math.abs(from.x), Math.abs(width - from.x)),
                Math.max(Math.abs(from.y), Math.abs(height - from.y))) + 20

            screen: modelData
            name: "yuos-theme-reveal"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
            mask: Region {}

            ScreencopyView {
                id: before

                anchors.fill: parent
                visible: false
                captureSource: overlay.modelData
                onHasContentChanged: {
                    if (hasContent)
                        root.pictures += 1;
                }
            }

            ShaderEffect {
                readonly property real uRadius: hole.radius
                readonly property vector2d uSize: Qt.vector2d(width, height)
                readonly property vector2d uFrom: Qt.vector2d(overlay.from.x, overlay.from.y)
                readonly property var source: ShaderEffectSource {
                    sourceItem: before
                    live: hole.radius < 0
                }

                anchors.fill: parent
                visible: before.hasContent
                fragmentShader: Qt.resolvedUrl("../../assets/shaders/reveal.frag.qsb")
            }

            NumberAnimation {
                id: hole

                property real radius: -40

                running: root.opening
                target: hole
                property: "radius"
                to: overlay.reach
                duration: Motion.ms(620)
                easing.type: Easing.InOutCubic
                onFinished: {
                    root.opening = false;
                    root.holding = false;
                }
            }
        }
    }
}
