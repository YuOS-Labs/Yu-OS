pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell.Services.UPower
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.State
import Caelestia.I18n
import qs.services

// Lucent-style Live Island: a small glass pill above (top dock: below) the dock that springs open
// when the playing track changes or power is plugged/unplugged. Silent during Do Not Disturb or fullscreen.
Item {
    id: root

    property bool suppressed: false
    property bool shown: false
    property string eventKind: ""
    property string eventTitle: ""
    property string eventSubtitle: ""
    property string eventArt: ""
    property color eventTint: Quiet.barAccent

    property bool mediaInitialized: false
    property string lastTrackKey: ""
    property bool powerInitialized: false
    property bool lastOnBattery: false

    readonly property int pillHeight: 36
    readonly property int pad: 4
    readonly property int targetWidth: eventKind === "media" ? 296 : 244
    readonly property bool isLight: Quiet.barPalette.light

    function trigger(kind: string, title: string, subtitle: string, art: string, tint: color): void {
        if (suppressed || !Quiet.barLiveIsland || PersistentState.doNotDisturb || Quiet.barVertical)
            return;
        eventKind = kind;
        eventTitle = title;
        eventSubtitle = subtitle;
        eventArt = art;
        eventTint = tint;
        shown = true;
        hideTimer.restart();
    }

    function checkMedia(): void {
        const player = Players.active;
        if (!player || !player.isPlaying || !player.trackTitle)
            return;
        const key = `${player.trackTitle}\u0000${player.trackArtist || ""}`;
        if (!mediaInitialized) {
            mediaInitialized = true;
            lastTrackKey = key;
            return;
        }
        if (key === lastTrackKey)
            return;
        lastTrackKey = key;
        trigger("media", player.trackTitle, player.trackArtist || player.identity || "", player.trackArtUrl || "", Quiet.barAccent);
    }

    Component.onCompleted: {
        lastOnBattery = UPower.onBattery;
        powerInitialized = true;
        const player = Players.active;
        if (player && player.isPlaying && player.trackTitle) {
            lastTrackKey = `${player.trackTitle}\u0000${player.trackArtist || ""}`;
            mediaInitialized = true;
        }
    }

    Connections {
        target: Players
        function onActiveChanged(): void {
            root.checkMedia();
        }
    }

    Connections {
        target: Players.active
        ignoreUnknownSignals: true
        function onTrackTitleChanged(): void {
            root.checkMedia();
        }
        function onIsPlayingChanged(): void {
            root.checkMedia();
        }
    }

    Connections {
        target: UPower
        function onOnBatteryChanged(): void {
            if (!root.powerInitialized || UPower.onBattery === root.lastOnBattery)
                return;
            root.lastOnBattery = UPower.onBattery;
            if (!UPower.displayDevice.isLaptopBattery)
                return;
            const pct = `${Math.round(UPower.displayDevice.percentage * 100)}%`;
            if (!UPower.onBattery)
                root.trigger("power", Tr.tr("Charging"), pct, "", "#32d74b");
            else
                root.trigger("power", Tr.tr("On battery"), pct, "", Quiet.barInk);
        }
    }

    Timer {
        id: hideTimer
        interval: 2400
        onTriggered: root.shown = false
    }

    visible: !Quiet.barVertical && (shown || island.opacity > 0.01)
    implicitWidth: targetWidth + 32
    implicitHeight: pillHeight + 24

    Item {
        id: island

        anchors.centerIn: parent
        width: root.shown ? root.targetWidth : root.pillHeight
        height: root.pillHeight
        opacity: root.shown ? 1.0 : 0.0
        scale: root.shown ? 1.0 : 0.72
        transformOrigin: Quiet.barPosition === "bottom" ? Item.Bottom : Item.Top

        Behavior on width {
            NumberAnimation {
                duration: root.shown ? 420 : 240
                easing.type: root.shown ? Easing.OutBack : Easing.InCubic
                easing.overshoot: 1.15
            }
        }
        Behavior on scale {
            NumberAnimation {
                duration: root.shown ? 420 : 240
                easing.type: root.shown ? Easing.OutBack : Easing.InCubic
                easing.overshoot: 1.15
            }
        }
        Behavior on opacity {
            NumberAnimation {
                duration: root.shown ? 140 : 210
                easing.type: Easing.OutCubic
            }
        }

        RectangularShadow {
            anchors.fill: surface
            radius: surface.radius
            blur: 24
            spread: -2
            offset.y: 6
            color: root.isLight ? Qt.rgba(10, 20, 40, 0.16) : Qt.rgba(0, 0, 0, 0.45)
        }

        ClippingRectangle {
            id: surface

            anchors.fill: parent
            radius: root.pillHeight / 2
            antialiasing: true
            color: root.isLight ? Qt.rgba(0.975, 0.982, 0.995, 0.92) : Qt.rgba(0.09, 0.10, 0.14, 0.90)
            border.width: 1
            border.color: root.isLight ? Qt.rgba(15, 23, 42, 0.10) : Qt.rgba(1, 1, 1, 0.18)

            // Subtle top specular highlight
            Rectangle {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                height: parent.height * 0.5
                gradient: Gradient {
                    GradientStop { position: 0.0; color: root.isLight ? Qt.rgba(1, 1, 1, 0.65) : Qt.rgba(1, 1, 1, 0.11) }
                    GradientStop { position: 1.0; color: "transparent" }
                }
            }

            Row {
                anchors.fill: parent
                anchors.margins: root.pad
                spacing: 9

                ClippingRectangle {
                    width: root.pillHeight - root.pad * 2
                    height: width
                    radius: width / 2
                    antialiasing: true
                    color: root.eventKind === "power"
                        ? Qt.alpha(root.eventTint, root.isLight ? 0.16 : 0.24)
                        : (root.isLight ? Qt.rgba(0, 0, 0, 0.06) : Qt.rgba(1, 1, 1, 0.10))

                    Image {
                        visible: root.eventArt !== ""
                        anchors.fill: parent
                        source: root.eventArt
                        fillMode: Image.PreserveAspectCrop
                        asynchronous: true
                    }

                    Shape {
                        visible: root.eventArt === ""
                        anchors.centerIn: parent
                        width: 14
                        height: 14
                        preferredRendererType: Shape.CurveRenderer

                        ShapePath {
                            strokeColor: root.eventKind === "power" ? root.eventTint : Quiet.barInk
                            strokeWidth: 1.5
                            capStyle: ShapePath.RoundCap
                            joinStyle: ShapePath.RoundJoin
                            fillColor: "transparent"
                            PathSvg {
                                path: root.eventKind === "power"
                                    ? "M8.2 1.2 L3.4 8.2 H7.2 L5.8 14.8 L11.2 7.4 H7.4 Z"
                                    : "M6 12.2 V4.2 L12.5 2.8 V10.8 M4.2 12.2 A1.8 1.8 0 1 0 6 12.2 M10.7 10.8 A1.8 1.8 0 1 0 12.5 10.8"
                            }
                        }
                    }
                }

                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.max(0, island.width - root.pillHeight - root.pad - 14)
                    spacing: 1

                    Text {
                        width: parent.width
                        text: root.eventTitle
                        color: Quiet.barInk
                        font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: root.eventSubtitle !== ""
                        width: parent.width
                        text: root.eventSubtitle
                        color: Quiet.barDim
                        font.pixelSize: Math.round(10.5 * GlobalConfig.appearance.font.scale)
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }
                }
            }
        }
    }
}
