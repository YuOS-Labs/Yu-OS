pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell.Services.UPower
import Quickshell.Widgets
import Caelestia
import Caelestia.Config
import Caelestia.State
import Caelestia.I18n
import qs.services

// Lucent-style unified Live Island: spring-animated frosted glass pill next to the dock
// for media track changes, power state changes, and all system Toaster notifications.
Item {
    id: root

    property bool suppressed: false
    property bool primaryScreen: true
    property bool shown: false
    readonly property alias pillItem: island
    property string eventKind: ""
    property string eventIcon: ""
    property string eventTitle: ""
    property string eventSubtitle: ""
    property string eventArt: ""
    property color eventTint: Quiet.barAccent
    property var lastToastRef: null
    property var activeToast: null

    property bool mediaInitialized: false
    property string lastTrackKey: ""
    property bool powerInitialized: false
    property bool lastOnBattery: false

    readonly property int pillHeight: 40
    readonly property int pad: 5
    readonly property bool isLight: Quiet.barPalette.light
    readonly property int contentTextWidth: Math.ceil(Math.max(titleMetrics.advanceWidth, subtitleMetrics.advanceWidth))
    readonly property int targetWidth: Math.max(
        eventKind === "media" ? 268 : 228,
        Math.min(372, contentTextWidth + pillHeight + pad * 2 + 26)
    )

    TextMetrics {
        id: titleMetrics
        font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
        font.weight: Font.DemiBold
        text: root.eventTitle
    }

    TextMetrics {
        id: subtitleMetrics
        font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
        text: root.eventSubtitle
    }

    function shouldShowToast(toast: Toast): bool {
        if (!suppressed)
            return true;
        if (GlobalConfig.utilities.toasts.fullscreen === "all")
            return true;
        if (GlobalConfig.utilities.toasts.fullscreen === "important")
            return toast.type === Toast.Warning || toast.type === Toast.Error;
        return false;
    }

    function tintForToast(type: int): color {
        if (type === Toast.Success)
            return isLight ? "#1f8a3c" : "#32d74b";
        if (type === Toast.Warning)
            return isLight ? "#c67800" : "#ff9f0a";
        if (type === Toast.Error)
            return isLight ? "#d70015" : "#ff453a";
        return Quiet.barAccent;
    }

    function svgForEvent(): string {
        if (eventKind === "power")
            return "M8.2 1.2 L3.4 8.2 H7.2 L5.8 14.8 L11.2 7.4 H7.4 Z";
        if (eventKind === "media")
            return "M6 12.2 V4.2 L12.5 2.8 V10.8 M4.2 12.2 A1.8 1.8 0 1 0 6 12.2 M10.7 10.8 A1.8 1.8 0 1 0 12.5 10.8";
        if (eventIcon === "photo_camera")
            return "M2.5 5.2 H5 L6.2 3.4 H9.8 L11 5.2 H13.5 V12.6 H2.5 Z M8 6.8 A2.1 2.1 0 1 0 8 11 A2.1 2.1 0 1 0 8 6.8 Z";
        if (eventIcon.indexOf("battery") !== -1)
            return "M2.2 5 H12.2 V11 H2.2 Z M13.5 6.8 V9.2 M7.2 6.5 V8.5 M7.2 9.6 V9.8";
        if (eventIcon.indexOf("vpn") !== -1)
            return "M8 2 L13 4.2 V7.8 C13 11 10.8 13.1 8 14 C5.2 13.1 3 11 3 7.8 V4.2 Z";
        if (eventIcon === "lock")
            return "M4.2 7.2 H11.8 V13 H4.2 Z M5.5 7.2 V5.2 A2.5 2.5 0 0 1 10.5 5.2 V7.2";
        if (eventIcon === "gamepad")
            return "M3.2 6 H12.8 L13.8 11.5 A1.6 1.6 0 0 1 11.4 12.5 L9.8 10.5 H6.2 L4.6 12.5 A1.6 1.6 0 0 1 2.2 11.5 Z M5.5 7.5 V9.5 M4.5 8.5 H6.5 M10.6 8.2 H10.8 M11.6 9.1 H11.8";
        if (eventIcon.indexOf("settings") !== -1)
            return "M2.5 5 H13.5 M2.5 11 H13.5 M6 3.5 V6.5 M10 9.5 V12.5";
        if (eventIcon === "check_circle_unread" || eventIcon === "success")
            return "M3.2 8.4 L6.4 11.6 L12.8 4.8";
        if (eventIcon === "warning")
            return "M8 2.4 L13.8 12.6 H2.2 Z M8 6.4 V9.2 M8 10.8 V11";
        if (eventIcon === "error")
            return "M8 2 A6 6 0 1 0 8 14 A6 6 0 1 0 8 2 Z M5.6 5.6 L10.4 10.4 M10.4 5.6 L5.6 10.4";
        return "M8 2 A6 6 0 1 0 8 14 A6 6 0 1 0 8 2 Z M8 5.2 V5.4 M8 7.2 V10.8";
    }

    function trigger(kind: string, title: string, subtitle: string, art: string, tint: color, iconName = "", durationMs = 2400, toastRef = null): void {
        if (kind !== "toast" && (suppressed || !Quiet.barLiveIsland || PersistentState.doNotDisturb))
            return;
        eventKind = kind;
        eventIcon = iconName || "";
        eventTitle = title;
        eventSubtitle = subtitle;
        eventArt = art;
        eventTint = tint;
        activeToast = toastRef;
        shown = true;
        hideTimer.interval = Math.max(2000, durationMs);
        hideTimer.restart();
    }

    function dismiss(): void {
        hideTimer.stop();
        shown = false;
        if (activeToast && !activeToast.closed)
            activeToast.close();
        activeToast = null;
    }

    function handleToasts(): void {
        const list = Toaster.toasts;
        if (!list || list.length === 0)
            return;
        const latest = list[0];
        if (!latest || latest.closed || latest === lastToastRef)
            return;
        lastToastRef = latest;
        if (!shouldShowToast(latest))
            return;
        if (primaryScreen) {
            if (latest.type === Toast.Error)
                Sounds.play("error");
            else if (latest.type === Toast.Success && latest.icon !== "photo_camera")
                Sounds.play("success");
        }
        const fallbackDuration = latest.type === Toast.Error ? 5200 : (latest.type === Toast.Warning ? 4400 : 3200);
        const duration = latest.timeout > 0 ? Math.max(2400, Math.min(6000, latest.timeout)) : fallbackDuration;
        const iconTag = latest.icon || (latest.type === Toast.Error ? "error" : (latest.type === Toast.Warning ? "warning" : (latest.type === Toast.Success ? "success" : "info")));
        trigger("toast", latest.title, latest.message, "", tintForToast(latest.type), iconTag, duration, latest);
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
        trigger("media", player.trackTitle, player.trackArtist || player.identity || "", player.trackArtUrl || "", Quiet.barAccent, "", 2400, null);
    }

    Component.onCompleted: {
        lastOnBattery = UPower.onBattery;
        powerInitialized = true;
        const player = Players.active;
        if (player && player.isPlaying && player.trackTitle) {
            lastTrackKey = `${player.trackTitle}\u0000${player.trackArtist || ""}`;
            mediaInitialized = true;
        }
        if (Toaster.toasts && Toaster.toasts.length > 0)
            lastToastRef = Toaster.toasts[0];
    }

    Connections {
        target: Toaster
        function onToastsChanged(): void {
            root.handleToasts();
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
                root.trigger("power", Tr.tr("Charging"), pct, "", root.isLight ? "#1f8a3c" : "#32d74b", "", 2400, null);
            else
                root.trigger("power", Tr.tr("On battery"), pct, "", Quiet.barInk, "", 2400, null);
        }
    }

    Timer {
        id: hideTimer
        interval: 2400
        onTriggered: {
            root.shown = false;
            root.activeToast = null;
        }
    }

    visible: shown || island.opacity > 0.01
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
                duration: Motion.ms(root.shown ? 420 : 240)
                easing.type: root.shown ? Easing.OutBack : Easing.InCubic
                easing.overshoot: 1.15
            }
        }
        Behavior on scale {
            NumberAnimation {
                duration: Motion.ms(root.shown ? 420 : 240)
                easing.type: root.shown ? Easing.OutBack : Easing.InCubic
                easing.overshoot: 1.15
            }
        }
        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(root.shown ? 140 : 210)
                easing.type: Easing.OutCubic
            }
        }

        RectangularShadow {
            anchors.fill: surface
            radius: surface.radius
            blur: 24
            spread: -2
            offset.y: 6
            color: root.isLight ? Qt.rgba(0, 0, 0, 0.14) : Qt.rgba(0, 0, 0, 0.45)
        }

        ClippingRectangle {
            id: surface

            anchors.fill: parent
            radius: root.pillHeight / 2
            antialiasing: true
            color: root.isLight ? Qt.rgba(0.988, 0.988, 0.988, 0.92) : Qt.rgba(0.11, 0.115, 0.13, 0.90)
            border.width: 1
            border.color: root.isLight ? Qt.rgba(0, 0, 0, 0.09) : Qt.rgba(1, 1, 1, 0.18)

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
                    color: (root.eventKind === "power" || root.eventKind === "toast")
                        ? Qt.alpha(root.eventTint, root.isLight ? 0.15 : 0.24)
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
                        width: 16
                        height: 16
                        scale: 0.92
                        preferredRendererType: Shape.CurveRenderer

                        ShapePath {
                            strokeColor: (root.eventKind === "power" || root.eventKind === "toast") ? root.eventTint : Quiet.barInk
                            strokeWidth: 1.5
                            capStyle: ShapePath.RoundCap
                            joinStyle: ShapePath.RoundJoin
                            fillColor: "transparent"
                            PathSvg {
                                path: root.svgForEvent()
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
                        font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }
                }
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                onClicked: root.dismiss()
            }
        }
    }
}
