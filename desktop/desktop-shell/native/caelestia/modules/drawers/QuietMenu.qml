pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import QtQuick.Controls.Basic
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import Quickshell.Bluetooth
import Quickshell.Widgets
import Quickshell.Services.SystemTray
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Services
import Caelestia.State
import qs.components
import qs.components.containers
import qs.services
import qs.utils

StyledWindow {
    id: root

    required property StyledWindow bar
    required property NotificationMenu notificationMenu
    property string page
    // The page on show. It stays while the panel fades out.
    property string displayedPage
    property Page shownPage
    property string pinId
    property real pinX
    readonly property bool opened: page !== ""
    property real reveal: opened ? 1 : 0
    // Once the panel is up, a change of page or content reshapes it.
    readonly property bool settled: opened && reveal > 0.4
    readonly property bool menuPage: ["pin", "bar", "tray", "traymenu", "power", "switch", "logout"].includes(displayedPage)
    readonly property bool contextMenu: ["pin", "bar", "tray", "traymenu"].includes(displayedPage)
    readonly property bool centeredDockPopup: !widgetAnchored && ["dockwidgets", "weather", "sysstats"].includes(displayedPage)
    readonly property int trayCols: Math.max(1, Math.min(4, Quiet.trayItems.length))
    readonly property int trayCellSize: 32
    readonly property int trayGridGap: 2
    property real widgetAnchorPos: -1
    property string widgetTriggerId: ""
    property string focusDockWidget: ""
    readonly property bool widgetAnchored: widgetAnchorPos >= 0 && !contextMenu
    // Where along the bar the panel was opened from; it grows out of there.
    property real openedAt: 0
    readonly property int barOffset: (Quiet.barAutoHide || bar.hasFullscreen) ? bar.outerExtent : 0
    readonly property int gap: 8
    readonly property int capsuleRightMargin: Quiet.barVertical
        ? 0
        : Math.max(8, Math.round((screen ? screen.width : 1280) - (bar.capsuleX + bar.capsuleWidth)))
    readonly property var backlight: screen ? Brightness.getMonitorForScreen(screen) : null
    property real virtualBrightness: 0.85
    property var trayMenus: []
    readonly property QsMenuHandle trayMenu: trayMenus.length > 0 ? trayMenus[trayMenus.length - 1] : null
    property string trayHoverText: ""
    property real trayHoverLocalY: 0
    property var trayHoverOwner: null

    readonly property bool fromBottom: Quiet.barPosition === "bottom"
    readonly property real panelPadding: paddingFor(displayedPage)
    // Which edge stays in place when the width changes: 0 the left one, 1 the right one.
    readonly property real steady: widgetAnchored || centeredDockPopup ? 0.5
        : contextMenu || Quiet.barPosition === "left" ? 0 : 1
    readonly property real panelWidth: Math.min(widthFor(displayedPage), width - 2 * gap)
    readonly property real panelHeight: Math.max(1, Math.min((shownPage?.implicitHeight ?? 0) + 2 * panelPadding,
        ["wifi", "bluetooth", "nearby"].includes(displayedPage) ? 400 : displayedPage === "dockwidgets" ? 500 : height,
        height - barOffset - 2 * gap))
    readonly property real panelX: {
        const end = width - panelWidth;
        if (Quiet.barPosition === "left")
            return barOffset + gap;
        if (Quiet.barPosition === "right")
            return end - barOffset - gap;
        if (widgetAnchored)
            return Math.max(gap, Math.min(end - gap, Math.round(widgetAnchorPos - panelWidth / 2)));
        if (centeredDockPopup)
            return Math.round(end / 2);
        if (contextMenu)
            return Math.max(gap, Math.min(end - gap, pinX));
        return end - capsuleRightMargin;
    }
    readonly property real panelY: {
        const end = height - panelHeight;
        if (Quiet.barVertical)
            return Math.max(gap, Math.min(end - gap, contextMenu ? pinX : Math.round(openedAt - panelHeight / 2)));
        return fromBottom ? end - barOffset - gap : barOffset + gap;
    }

    function widthFor(name: string): real {
        switch (name) {
        case "tray":
            return trayCols * trayCellSize + (trayCols - 1) * trayGridGap + 2 * Quiet.menuPadding;
        case "traymenu":
            return 224;
        case "pin":
        case "bar":
            return 212;
        case "power":
        case "switch":
        case "logout":
            return 232;
        case "wifi":
        case "bluetooth":
            return 268;
        case "nearby":
            return 288;
        case "weather":
            return 332;
        case "sysstats":
            return 336;
        case "dockwidgets":
            return 556;
        case "overview":
            return Players.active !== null ? 540 : Math.max(468, Math.round(468 * GlobalConfig.appearance.font.scale));
        default:
            return 348;
        }
    }

    function paddingFor(name: string): real {
        return ["pin", "bar", "tray", "traymenu", "power", "switch"].includes(name) ? Quiet.menuPadding
            : ["control", "wifi", "bluetooth", "nearby"].includes(name) ? Quiet.panelPadding : 14;
    }

    function formatMediaTime(sec: real): string {
        if (!isFinite(sec) || sec < 0)
            return "0:00";
        const total = Math.floor(sec);
        const h = Math.floor(total / 3600);
        const m = Math.floor((total % 3600) / 60);
        const s = (total % 60).toString().padStart(2, "0");
        return h > 0 ? `${h}:${m.toString().padStart(2, "0")}:${s}` : `${m}:${s}`;
    }

    // Keep the last page and its anchor for the exit, but release input immediately.
    onPageChanged: {
        if (page !== "tray")
            trayHoverText = "";
        glide.row = null;
        if (page !== "") {
            displayedPage = page;
            scroll.contentY = 0;
            if (page === "overview") {
                calendar.reset();
            } else if (page === "control") {
                Audio.refresh();
                Brightness.refresh();
                Quiet.refreshNightLight();
                Quiet.refreshNearby(true);
            } else if (page === "nearby") {
                Quiet.refreshNearby(false);
            } else if (page === "notificationhistory") {
                Notifs.loadHistory();
            } else if (page === "weather") {
                Weather.reload();
            } else if (page === "dockwidgets") {
                WidgetHub.reloadCatalog();
            } else if (page === "power") {
                UserSwitch.refresh();
            }
        }
        WidgetHub.previewActive = opened && (page === "dockwidgets" || page === "sysstats");
    }

    Timer {
        interval: 2000
        repeat: true
        running: root.opened && root.displayedPage === "nearby"
        onTriggered: Quiet.refreshNearby(true)
    }
    onOpenedChanged: {
        WidgetHub.previewActive = opened && (displayedPage === "dockwidgets" || displayedPage === "sysstats");
        if (opened)
            scroll.forceActiveFocus();
        else
            trayHoverText = "";
    }

    Behavior on reveal {
        NumberAnimation {
            duration: Motion.ms(root.opened ? 160 : 120)
            easing.type: Easing.OutCubic
        }
    }

    name: "yuos-top-menu"
    visible: opened || reveal > 0
    // The window stays put while the panel inside it moves and changes shape.
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    exclusiveZone: 0
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: opened ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        readonly property bool shown: root.opened || root.reveal > 0.08

        x: Math.round(surface.shownX)
        y: Math.round(surface.shownY)
        width: shown ? Math.round(surface.width * surface.scale) : 0
        height: shown ? Math.round(surface.height * surface.scale) : 0
        radius: Math.round(surface.radius * surface.scale)

        Region {
            x: Math.round(trayName.x)
            y: Math.round(trayName.y)
            width: trayName.visible ? Math.round(trayName.width) : 0
            height: trayName.visible ? Math.round(trayName.height) : 0
            radius: trayName.radius
        }
    }

    mask: Region {
        // Fixed bounds avoid updating the compositor's input region on every animation frame.
        x: root.panelX
        y: root.panelY
        width: root.opened ? root.panelWidth : 0
        height: root.opened ? root.panelHeight : 0
        radius: surface.radius
    }

    function toggle(name: string, position: real): void {
        if (page === name && !widgetAnchored) {
            page = "";
        } else {
            openedAt = position;
            widgetTriggerId = "";
            widgetAnchorPos = -1;
            displayedPage = name;
            page = name;
        }
    }

    function toggleWidgetPopup(name: string, triggerId: string, pos: real): void {
        if (page === name && widgetAnchored && widgetTriggerId === triggerId) {
            page = "";
            return;
        }
        openedAt = pos;
        widgetTriggerId = triggerId;
        widgetAnchorPos = pos;
        displayedPage = name;
        page = name;
    }

    function openPin(id: string, x: real): void {
        displayedPage = "pin";
        pinId = id;
        pinX = x;
        openedAt = x + 18;
        page = "pin";
    }

    function openBarMenu(pos: real): void {
        displayedPage = "bar";
        pinId = "";
        focusDockWidget = "";
        pinX = pos;
        openedAt = pos;
        page = "bar";
    }

    function openDockWidgets(widgetId: string, pos: real): void {
        if (page === "dockwidgets" && (!widgetId || focusDockWidget === widgetId)) {
            page = "";
            focusDockWidget = "";
            return;
        }
        focusDockWidget = widgetId || "";
        widgetTriggerId = widgetId || "dockwidgets";
        widgetAnchorPos = isFinite(pos) ? pos : -1;
        openedAt = pos;
        displayedPage = "dockwidgets";
        page = "dockwidgets";
    }

    function openTray(pos: real): void {
        if (page === "tray" || page === "traymenu") {
            page = "";
            return;
        }
        displayedPage = "tray";
        pinX = pos;
        openedAt = pos + 12;
        page = "tray";
    }

    function openTrayMenu(item: SystemTrayItem): void {
        if (!item.hasMenu) {
            page = "";
            item.secondaryActivate();
            return;
        }
        trayMenus = [item.menu];
        displayedPage = "traymenu";
        page = "traymenu";
    }

    function settings(targetPage: string): void {
        page = "";
        Quiet.openSettings(targetPage || "");
    }

    // They leave one after another, from the top.
    function clearNotifications(): void {
        for (let i = 0; i < open.count; ++i)
            sweep.rows.push(open.itemAt(i));
        sweep.start();
    }

    Timer {
        id: sweep

        property var rows: []

        interval: 45
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            rows.shift()?.leave();
            if (rows.length === 0)
                stop();
        }
    }

    // Only one window can hold it, and a second one taking it would close this.
    HyprlandFocusGrab {
        active: root.opened && !root.notificationMenu.shown
        windows: [root, root.bar]
        onCleared: root.page = ""
    }

    // The four edges share one spring, so an edge that stays in place stays still.
    component Edge: Spring {
        stiffness: 320
        damping: 32
        animated: root.settled
    }

    Edge {
        id: panelLeft

        target: root.panelX
    }

    Edge {
        id: panelTop

        target: root.panelY
    }

    Edge {
        id: panelWide

        target: root.panelWidth
    }

    Edge {
        id: panelTall

        target: root.panelHeight
    }

    Spring {
        id: grow

        target: root.opened ? 1 : 0
        stiffness: 420
        damping: 36
        precision: 0.002
    }

    // The tray icon under the pointer by name, beside the panel so that it covers no icon.
    Glass {
        id: trayName

        readonly property real beyond: root.panelX + root.panelWidth + 8
        property string name

        x: beyond + width <= root.width - 8 ? beyond : root.panelX - width - 8
        y: beside.value
        width: trayNameText.implicitWidth + 22
        height: trayNameText.implicitHeight + 10
        radius: height / 2
        lift: 0.3
        opacity: root.trayHoverText === "" ? 0 : 1
        visible: opacity > 0

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(110)
            }
        }

        Binding on name {
            when: root.trayHoverText !== ""
            restoreMode: Binding.RestoreNone
            value: root.trayHoverText
        }

        Spring {
            id: beside

            target: root.panelY + root.trayHoverLocalY - trayName.height / 2
            animated: trayName.opacity > 0
        }

        Text {
            id: trayNameText

            anchors.centerIn: parent
            text: trayName.name
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: Font.Medium
        }
    }

    Glass {
        id: surface

        readonly property real originX: Quiet.barVertical
            ? (Quiet.barPosition === "left" ? 0 : width)
            : Math.max(0, Math.min(width, root.openedAt - x))
        readonly property real originY: Quiet.barVertical
            ? Math.max(0, Math.min(height, root.openedAt - y))
            : (root.fromBottom ? height : 0)
        readonly property real shownX: x + originX * (1 - scale)
        readonly property real shownY: y + originY * (1 - scale)

        x: panelLeft.value
        y: panelTop.value
        width: panelWide.value
        height: panelTall.value
        radius: root.menuPage ? Quiet.menuRadius : Quiet.panelRadius
        opacity: root.reveal
        transformOrigin: Item.TopLeft
        scale: 0.92 + 0.08 * grow.value
        transform: Translate {
            x: surface.originX * (1 - surface.scale)
            y: surface.originY * (1 - surface.scale)
        }

        Behavior on radius {
            enabled: root.settled
            NumberAnimation {
                duration: Motion.ms(220)
                easing.type: Easing.OutCubic
            }
        }

        Item {
            anchors.fill: parent
            clip: true

            Flickable {
                id: scroll

                anchors.fill: parent
                anchors.margins: root.panelPadding
                contentHeight: root.shownPage?.implicitHeight ?? 0
                boundsBehavior: Flickable.StopAtBounds
                acceptedButtons: Qt.NoButton
                enabled: root.opened
                focus: true
                Keys.priority: Keys.BeforeItem
                Keys.onEscapePressed: root.page = ""
                ScrollBar.vertical: ScrollBar {
                    policy: panelTall.running ? ScrollBar.AlwaysOff : ScrollBar.AsNeeded
                }

                Glide {
                    id: glide

                    radius: root.menuPage ? Quiet.rowRadius : Quiet.tileRadius
                }

                Page {
                    name: "control"
                    spacing: 8

                    GridLayout {
                        Layout.fillWidth: true
                        columns: 2
                        rowSpacing: 8
                        columnSpacing: 8

                        ControlTile {
                            Layout.fillWidth: true
                            title: Nmcli.active?.ssid || Tr.tr("Wi-Fi")
                            toggled: Nmcli.wifiEnabled
                            hasMore: true
                            drawing: "M1.5 5 Q8 -0.5 14.5 5 M4 8 Q8 4.5 12 8 M6.5 11 Q8 9.5 9.5 11 M8 13.5 H8.1"
                            onClicked: Nmcli.toggleWifi(null)
                            onMoreClicked: root.page = "wifi"
                        }
                        ControlTile {
                            Layout.fillWidth: true
                            title: Tr.tr("Bluetooth")
                            toggled: Bluetooth.defaultAdapter?.enabled ?? false
                            hasMore: true
                            drawing: "M8 1.5 L12 5.2 4 11.6 M8 14.5 L12 10.8 4 4.4 M8 1.5 V14.5"
                            onClicked: {
                                if (Bluetooth.defaultAdapter)
                                    Bluetooth.defaultAdapter.enabled = !Bluetooth.defaultAdapter.enabled;
                                else
                                    root.page = "bluetooth";
                            }
                            onMoreClicked: root.page = "bluetooth"
                        }
                        ControlTile {
                            Layout.fillWidth: true
                            title: Tr.tr("AirDrop")
                            toggled: Quiet.nearbyActive
                            hasMore: true
                            drawing: "M3.1 11.6 A6 6 0 1 1 12.9 11.6 M4.9 10.4 A3.8 3.8 0 1 1 11.1 10.4 M6.7 9.1 A1.6 1.6 0 1 1 9.3 9.1 M8 12.5 H8.1"
                            onClicked: {
                                if (Quiet.nearbyActive)
                                    Quiet.stopNearby();
                                else
                                    root.page = "nearby";
                            }
                            onMoreClicked: root.page = "nearby"
                        }
                        ControlTile {
                            Layout.fillWidth: true
                            title: Tr.tr("Night Light")
                            toggled: Quiet.nightLightActive
                            drawing: "M2 11.5 H14 M4.5 11.5 A3.5 3.5 0 0 1 11.5 11.5 M8 3 V5.2 M3.7 5.5 L5.1 6.9 M12.3 5.5 L10.9 6.9"
                            onClicked: Quiet.toggleNightLight()
                        }
                        ControlTile {
                            Layout.fillWidth: true
                            Layout.columnSpan: 2
                            title: Tr.tr("Do not disturb")
                            toggled: PersistentState.doNotDisturb
                            drawing: "M11.5 2.5 A5.5 5.5 0 1 0 13.5 11.5 A4.5 4.5 0 0 1 11.5 2.5 Z"
                            onClicked: PersistentState.doNotDisturb = !PersistentState.doNotDisturb
                        }
                    }

                    LevelSlider {
                        Layout.fillWidth: true
                        Accessible.name: Tr.tr("Display")
                        drawing: "M8 4.5 A3.5 3.5 0 1 0 8 11.5 A3.5 3.5 0 1 0 8 4.5 Z M8 1.2 V2.6 M8 13.4 V14.8 M1.2 8 H2.6 M13.4 8 H14.8 M3.2 3.2 L4.2 4.2 M11.8 11.8 L12.8 12.8 M12.8 3.2 L11.8 4.2 M4.2 11.8 L3.2 12.8"
                        reading: (root.backlight?.available ?? false) ? root.backlight.brightness : root.virtualBrightness
                        onMoved: value => {
                            if (root.backlight?.adjustable ?? false)
                                root.backlight.setBrightness(value);
                            else
                                root.virtualBrightness = value;
                        }
                    }
                    LevelSlider {
                        Layout.fillWidth: true
                        Accessible.name: Tr.tr("Sound")
                        drawing: Audio.muted
                            ? "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.8 L14.4 10.2 M14.4 5.8 L11.2 10.2"
                            : "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.4 Q13 8 11.2 10.6 M12.8 3.6 Q15.5 8 12.8 12.4"
                        reading: Audio.muted ? 0 : Audio.volume
                        onIconClicked: Audio.setMuted(false, !Audio.muted)
                        onMoved: value => Audio.setVolume(value)
                    }
                }

                Page {
                    id: wifiPage

                    name: "wifi"
                    depth: 1

                    PageHeader {
                        title: Tr.tr("Wi-Fi")
                        back: "control"

                        MiniSwitch {
                            checked: Nmcli.wifiEnabled
                            onToggled: Nmcli.toggleWifi(null)
                        }
                    }

                    Repeater {
                        model: root.visible && wifiPage.visible ? Nmcli.networks : []
                        delegate: ListRow {
                            id: wifiRow

                            required property var modelData
                            readonly property int sig: modelData.strength ?? 0

                            onClicked: {
                                if (!modelData.active && (!modelData.isSecure || Nmcli.hasSavedProfile(modelData.ssid))) {
                                    Nmcli.connectToNetworkWithPasswordCheck(modelData.ssid, modelData.isSecure, () => {}, modelData.bssid || "");
                                } else {
                                    root.settings("network-and-wireless");
                                }
                            }
                            contentItem: RowLayout {
                                spacing: 9

                                ControlIcon {
                                    color: wifiRow.modelData.active ? Quiet.accentInk : Quiet.ink
                                    drawing: wifiRow.sig >= 65
                                        ? "M1.8 5.4 Q8 0.4 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                                        : wifiRow.sig >= 35
                                            ? "M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                                            : "M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: wifiRow.modelData.ssid || Tr.tr("Hidden network")
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                                    font.weight: wifiRow.modelData.active ? Font.DemiBold : Font.Normal
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                }
                                ControlIcon {
                                    visible: Boolean(wifiRow.modelData.isSecure) && !wifiRow.modelData.active
                                    size: 12
                                    color: Quiet.dim
                                    drawing: "M5 7 V5 A3 3 0 0 1 11 5 V7 M3.8 7 H12.2 V13.5 H3.8 Z"
                                }
                                ControlIcon {
                                    visible: Boolean(wifiRow.modelData.active)
                                    size: 13
                                    weight: 1.8
                                    color: Quiet.accentInk
                                    drawing: "M3 8.5 L6.5 12 L13 4.5"
                                }
                            }
                        }
                    }

                    Separator {}

                    PinMenuItem {
                        label: Tr.tr("Network Settings…")
                        drawing: "M2.5 4.5 H13.5 M2.5 8 H13.5 M2.5 11.5 H13.5 M5.5 3 V6 M10.5 6.5 V9.5 M6.5 10 V13"
                        onClicked: root.settings("network-and-wireless")
                    }
                }

                Page {
                    id: bluetoothPage

                    name: "bluetooth"
                    depth: 1

                    PageHeader {
                        title: Tr.tr("Bluetooth")
                        back: "control"

                        MiniSwitch {
                            checked: Bluetooth.defaultAdapter?.enabled ?? false
                            enabled: Bluetooth.defaultAdapter !== null
                            onToggled: {
                                if (Bluetooth.defaultAdapter)
                                    Bluetooth.defaultAdapter.enabled = !Bluetooth.defaultAdapter.enabled;
                            }
                        }
                    }

                    Repeater {
                        model: root.visible && bluetoothPage.visible ? Bluetooth.devices : []
                        delegate: ListRow {
                            id: btRow

                            required property var modelData

                            onClicked: modelData.connected = !modelData.connected
                            contentItem: RowLayout {
                                spacing: 9

                                ControlIcon {
                                    color: btRow.modelData.connected ? Quiet.accentInk : Quiet.ink
                                    drawing: "M8 1.8 L11.8 5.2 4.2 11.4 M8 14.2 L11.8 10.8 4.2 4.6 M8 1.8 V14.2"
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: btRow.modelData.name || btRow.modelData.deviceName || btRow.modelData.address
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                                    font.weight: btRow.modelData.connected ? Font.DemiBold : Font.Normal
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                }
                                ControlIcon {
                                    visible: Boolean(btRow.modelData.connected)
                                    size: 13
                                    weight: 1.8
                                    color: Quiet.accentInk
                                    drawing: "M3 8.5 L6.5 12 L13 4.5"
                                }
                            }
                        }
                    }

                    Separator {}

                    PinMenuItem {
                        label: Tr.tr("Bluetooth Settings…")
                        drawing: "M2.5 4.5 H13.5 M2.5 8 H13.5 M2.5 11.5 H13.5 M5.5 3 V6 M10.5 6.5 V9.5 M6.5 10 V13"
                        onClicked: root.settings("bluetooth")
                    }
                }

                Page {
                    id: nearbyPage

                    name: "nearby"
                    depth: 1
                    spacing: 6

                    PageHeader {
                        title: Tr.tr("AirDrop")
                        back: "control"

                        QuietButton {
                            text: Quiet.nearbyActive ? Tr.tr("Stop") : Tr.tr("Refresh")
                            enabled: !Quiet.nearbyBusy && (!Quiet.nearbyActive || Quiet.nearbyPhase !== "stopping")
                            font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                            topPadding: 3
                            bottomPadding: 3
                            leftPadding: 10
                            rightPadding: 10
                            cornerRadius: 11
                            onClicked: {
                                if (Quiet.nearbyActive)
                                    Quiet.stopNearby();
                                else
                                    Quiet.refreshNearby(false);
                            }
                        }
                    }

                    Text {
                        visible: Quiet.nearbyError !== ""
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        text: Quiet.nearbyError
                        color: Quiet.light ? "#d70015" : "#ff453a"
                        font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: Quiet.nearbyView === null && Quiet.nearbyPolling
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        Layout.topMargin: 4
                        Layout.bottomMargin: 4
                        text: Tr.tr("Checking radio…")
                        color: Quiet.dim
                        font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: Quiet.nearbyView !== null && !Quiet.nearbyAvailable
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        Layout.topMargin: 2
                        Layout.bottomMargin: 2
                        text: (Quiet.nearbyView?.probe?.diagnostics && Quiet.nearbyView.probe.diagnostics.length > 0)
                            ? String(Quiet.nearbyView.probe.diagnostics[0])
                            : Tr.tr("Compatible Wi-Fi radio unavailable")
                        color: Quiet.dim
                        font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: Quiet.nearbyBusy && !Quiet.nearbyActive
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        Layout.topMargin: 2
                        Layout.bottomMargin: 2
                        text: Tr.tr("Starting AirDrop…")
                        color: Quiet.dim
                        font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                        textFormat: Text.PlainText
                    }

                    RowLayout {
                        visible: !Quiet.nearbyActive && Quiet.nearbyAvailable
                        Layout.fillWidth: true
                        spacing: 6

                        QuietButton {
                            Layout.fillWidth: true
                            implicitHeight: 30
                            highlighted: true
                            enabled: !Quiet.nearbyBusy
                            text: Tr.tr("Receive")
                            font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                            onClicked: {
                                if (Quiet.requestNearbyStart(true))
                                    root.page = "";
                            }
                        }
                        QuietButton {
                            Layout.fillWidth: true
                            implicitHeight: 30
                            enabled: !Quiet.nearbyBusy
                            text: Tr.tr("Send")
                            font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                            onClicked: {
                                if (Quiet.requestNearbyStart(false))
                                    root.page = "";
                            }
                        }
                    }

                    RowLayout {
                        visible: Quiet.nearbyActive
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        spacing: 6

                        Rectangle {
                            width: 7
                            height: 7
                            radius: 3.5
                            color: Quiet.light ? "#1f8a3c" : "#32d74b"
                        }
                        Text {
                            Layout.fillWidth: true
                            text: Quiet.nearbySession?.receive ? Tr.tr("Receiving (Everyone · 5m)") : Tr.tr("Ready to send")
                            color: Quiet.ink
                            font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }
                    }

                    Text {
                        visible: Quiet.nearbyActive && Boolean(Quiet.nearbySession?.message)
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 6
                        text: `${Quiet.nearbySession?.message || ""}`
                        color: Quiet.dim
                        font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                    }

                    Repeater {
                        model: (root.visible && nearbyPage.visible && Quiet.nearbySession?.offers) ? Quiet.nearbySession.offers : []
                        delegate: Rectangle {
                            id: offerCard
                            required property var modelData
                            readonly property bool pending: `${modelData?.phase || ""}` === "offered"
                            Layout.fillWidth: true
                            implicitHeight: offerCol.implicitHeight + 12
                            radius: Quiet.tileRadius
                            color: Quiet.field

                            ColumnLayout {
                                id: offerCol
                                anchors.fill: parent
                                anchors.margins: 6
                                spacing: 4

                                Text {
                                    Layout.fillWidth: true
                                    text: `${offerCard.modelData?.sender || ""}`
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                                    font.weight: Font.DemiBold
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: (offerCard.modelData?.files || []).map(f => f.name).join(", ")
                                    color: Quiet.dim
                                    font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                }
                                RowLayout {
                                    visible: offerCard.pending
                                    Layout.fillWidth: true
                                    spacing: 6
                                    QuietButton {
                                        Layout.fillWidth: true
                                        implicitHeight: 26
                                        highlighted: true
                                        enabled: !Quiet.nearbyBusy && Quiet.nearbyReady
                                        text: Tr.tr("Accept")
                                        font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                        onClicked: Quiet.decideNearby(`${offerCard.modelData.id}`, true)
                                    }
                                    QuietButton {
                                        Layout.fillWidth: true
                                        implicitHeight: 26
                                        enabled: !Quiet.nearbyBusy
                                        text: Tr.tr("Decline")
                                        font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                        onClicked: Quiet.decideNearby(`${offerCard.modelData.id}`, false)
                                    }
                                }
                            }
                        }
                    }

                    RowLayout {
                        visible: Quiet.nearbyActive
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 2
                        spacing: 4

                        Text {
                            Layout.fillWidth: true
                            text: Tr.tr("Devices")
                            color: Quiet.dim
                            font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                            font.weight: Font.Medium
                        }
                        QuietButton {
                            implicitHeight: 24
                            topPadding: 2
                            bottomPadding: 2
                            leftPadding: 8
                            rightPadding: 8
                            enabled: !Quiet.nearbyBusy && Quiet.nearbyReady && !(Quiet.nearbySession?.discovering ?? false)
                            text: (Quiet.nearbySession?.discovering ?? false) ? Tr.tr("Scanning…") : Tr.tr("Scan")
                            font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                            onClicked: Quiet.scanNearby()
                        }
                    }

                    Repeater {
                        model: (root.visible && nearbyPage.visible && Quiet.nearbySession?.peers) ? Quiet.nearbySession.peers : []
                        delegate: QuietButton {
                            id: peerRow
                            required property var modelData
                            readonly property bool selected: Quiet.nearbySelectedPeer === `${modelData?.id || ""}`
                            Layout.fillWidth: true
                            implicitHeight: 28
                            topPadding: 0
                            bottomPadding: 0
                            leftPadding: 8
                            rightPadding: 8
                            highlighted: selected
                            onClicked: Quiet.nearbySelectedPeer = `${modelData?.id || ""}`
                            contentItem: RowLayout {
                                spacing: 6
                                Text {
                                    Layout.fillWidth: true
                                    text: `${peerRow.modelData?.name || ""}`
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                                    elide: Text.ElideRight
                                    textFormat: Text.PlainText
                                }
                                Text {
                                    visible: peerRow.selected
                                    text: "✓"
                                    color: Quiet.accentInk
                                    font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                    font.weight: Font.Bold
                                }
                            }
                        }
                    }

                    RowLayout {
                        visible: Quiet.nearbyActive
                        Layout.fillWidth: true
                        Layout.leftMargin: 6
                        Layout.rightMargin: 2
                        spacing: 4

                        Text {
                            Layout.fillWidth: true
                            text: Tr.tr("Files")
                            color: Quiet.dim
                            font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                            font.weight: Font.Medium
                        }
                        QuietButton {
                            implicitHeight: 24
                            topPadding: 2
                            bottomPadding: 2
                            leftPadding: 8
                            rightPadding: 8
                            enabled: !Quiet.nearbyBusy
                            text: Tr.tr("Add")
                            font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                            onClicked: Quiet.pickNearbyFiles()
                        }
                    }

                    Repeater {
                        model: (root.visible && nearbyPage.visible && Quiet.nearbyActive) ? Quiet.nearbyFiles : []
                        delegate: RowLayout {
                            id: fileRow
                            required property string modelData
                            Layout.fillWidth: true
                            Layout.leftMargin: 8
                            Layout.rightMargin: 2
                            spacing: 4

                            Text {
                                Layout.fillWidth: true
                                text: fileRow.modelData.split("/").pop() || fileRow.modelData
                                color: Quiet.ink
                                font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                            }
                            QuietButton {
                                implicitWidth: 20
                                implicitHeight: 20
                                padding: 0
                                text: "\u00d7"
                                onClicked: Quiet.removeNearbyFile(fileRow.modelData)
                            }
                        }
                    }

                    QuietButton {
                        visible: Quiet.nearbyActive && Quiet.nearbySelectedPeer !== "" && Quiet.nearbyFiles.length > 0
                        Layout.fillWidth: true
                        implicitHeight: 28
                        highlighted: true
                        enabled: !Quiet.nearbyBusy && Quiet.nearbyReady
                        text: Tr.tr("Send files")
                        font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                        onClicked: Quiet.sendNearby(Quiet.nearbySelectedPeer)
                    }

                    Repeater {
                        model: (root.visible && nearbyPage.visible && Quiet.nearbySession?.transfers) ? Quiet.nearbySession.transfers : []
                        delegate: RowLayout {
                            id: txRow
                            required property var modelData
                            Layout.fillWidth: true
                            Layout.leftMargin: 8
                            Layout.rightMargin: 4
                            spacing: 6

                            Text {
                                Layout.fillWidth: true
                                text: `${txRow.modelData?.peer || ""} · ${Quiet.transferPhaseLabel(`${txRow.modelData?.phase || ""}`)}`
                                color: Quiet.dim
                                font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                            }
                            QuietButton {
                                visible: !(txRow.modelData?.incoming ?? true) && `${txRow.modelData?.phase || ""}` === "sending"
                                implicitHeight: 22
                                topPadding: 1
                                bottomPadding: 1
                                leftPadding: 6
                                rightPadding: 6
                                text: Tr.tr("Cancel")
                                font.pixelSize: Math.max(11, Math.round(10 * GlobalConfig.appearance.font.scale))
                                onClicked: Quiet.cancelNearby(`${txRow.modelData.id}`)
                            }
                        }
                    }

                    Separator { visible: Quiet.nearbyInbox !== "" }
                    PinMenuItem {
                        visible: Quiet.nearbyInbox !== ""
                        label: Tr.tr("Open Inbox")
                        drawing: "M2.5 4.5 H6.5 L8 6 H13.5 V12.5 H2.5 Z"
                        onClicked: {
                            root.page = "";
                            Quiet.openNearbyInbox();
                        }
                    }
                }

                Page {
                    id: dockWidgetsLayout
                    name: "dockwidgets"
                    spacing: 10

                    readonly property bool isLight: Quiet.barPalette.light
                    readonly property real fScale: GlobalConfig.appearance.font.scale
                    readonly property string screenName: root.screen?.name ?? ""
                    readonly property var catalog: WidgetHub.allItems.filter(item => !item.desktopOnly)

                    function previewTempText(): string {
                        return WidgetHub.currentTempText(true);
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Text {
                            Layout.fillWidth: true
                            text: Tr.tr("Widgets")
                            color: Quiet.ink
                            font.pixelSize: Math.round(14 * dockWidgetsLayout.fScale)
                            font.weight: Font.DemiBold
                        }

                        QuietButton {
                            implicitHeight: 28
                            leftPadding: 10
                            rightPadding: 10
                            cornerRadius: 14
                            onClicked: {
                                root.focusDockWidget = "";
                                root.page = "";
                                ShellState.widgetGalleryRequested("__all__");
                            }
                            contentItem: Text {
                                text: Tr.tr("Desktop Gallery…")
                                color: Quiet.ink
                                font.pixelSize: Math.round(11.5 * dockWidgetsLayout.fScale)
                                font.weight: Font.Medium
                                horizontalAlignment: Text.AlignHCenter
                                verticalAlignment: Text.AlignVCenter
                            }
                        }

                        QuietButton {
                            implicitHeight: 28
                            leftPadding: 10
                            rightPadding: 10
                            cornerRadius: 14
                            onClicked: root.settings("panel")
                            contentItem: Text {
                                text: Tr.tr("Settings…")
                                color: Quiet.ink
                                font.pixelSize: Math.round(11.5 * dockWidgetsLayout.fScale)
                                font.weight: Font.Medium
                                horizontalAlignment: Text.AlignHCenter
                                verticalAlignment: Text.AlignVCenter
                            }
                        }

                        QuietButton {
                            implicitHeight: 28
                            leftPadding: 11
                            rightPadding: 11
                            cornerRadius: 14
                            highlighted: Quiet.barDockWidgets
                            onClicked: Quiet.setBarDockWidgets(!Quiet.barDockWidgets)
                            contentItem: Text {
                                text: Quiet.barDockWidgets ? Tr.tr("Dock On") : Tr.tr("Dock Off")
                                color: Quiet.ink
                                font.pixelSize: Math.round(11.5 * dockWidgetsLayout.fScale)
                                font.weight: Font.DemiBold
                                horizontalAlignment: Text.AlignHCenter
                                verticalAlignment: Text.AlignVCenter
                            }
                        }

                        QuietButton {
                            implicitWidth: 28
                            implicitHeight: 28
                            padding: 0
                            cornerRadius: 14
                            onClicked: {
                                root.focusDockWidget = "";
                                root.page = "";
                            }
                            contentItem: Item {
                                Shape {
                                    anchors.centerIn: parent
                                    width: 16
                                    height: 16
                                    preferredRendererType: Shape.CurveRenderer
                                    ShapePath {
                                        fillColor: "transparent"
                                        strokeColor: Quiet.ink
                                        strokeWidth: 1.5
                                        capStyle: ShapePath.RoundCap
                                        PathSvg { path: "M4.5 4.5 L11.5 11.5 M11.5 4.5 L4.5 11.5" }
                                    }
                                }
                            }
                        }
                    }

                    GridLayout {
                        Layout.fillWidth: true
                        columns: 2
                        columnSpacing: 10
                        rowSpacing: 10

                        Repeater {
                            model: dockWidgetsLayout.catalog
                            delegate: Rectangle {
                                id: pickerCard
                                required property var modelData
                                readonly property string wid: modelData.key
                                readonly property bool isApp: !modelData.isSystem
                                readonly property int activeIndex: Quiet.activeDockWidgets.indexOf(wid)
                                readonly property bool added: Quiet.barDockWidgets && activeIndex >= 0
                                readonly property bool onDesktop: WidgetHub.isOnDesktop(wid, dockWidgetsLayout.screenName)
                                readonly property bool focused: root.focusDockWidget === wid

                                Layout.fillWidth: true
                                Layout.alignment: Qt.AlignTop
                                implicitHeight: cardCol.implicitHeight + 18
                                radius: 13
                                color: (added || onDesktop) ? Quiet.selected : Quiet.field
                                border.width: focused ? 1.5 : 1
                                border.color: focused ? Quiet.accent : ((added || onDesktop) ? Qt.alpha(Quiet.accent, 0.42) : Quiet.line)

                                ColumnLayout {
                                    id: cardCol
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.leftMargin: 10
                                    anchors.rightMargin: 10
                                    anchors.topMargin: 9
                                    spacing: 8

                                    // 1:1 Authentic CoolDock Tile Preview Box
                                    Rectangle {
                                        Layout.fillWidth: true
                                        Layout.preferredHeight: 44
                                        radius: 10
                                        color: dockWidgetsLayout.isLight ? Qt.rgba(0, 0, 0, 0.045) : Qt.rgba(0, 0, 0, 0.26)
                                        border.width: 1
                                        border.color: dockWidgetsLayout.isLight ? Qt.rgba(0, 0, 0, 0.06) : Qt.rgba(1, 1, 1, 0.08)

                                        // Inner Dock Tile Replica
                                        ClippingRectangle {
                                            anchors.centerIn: parent
                                            width: pickerCard.wid === "now_playing" ? 168
                                                : (pickerCard.isApp ? 152
                                                : (pickerCard.wid === "net_sparkline" ? 114
                                                : (pickerCard.wid === "cpu_sparkline" || pickerCard.wid === "dot_progress" || pickerCard.wid === "pomodoro" ? 102
                                                : (pickerCard.wid === "weather" ? 96 : 74))))
                                            height: 34
                                            radius: 9
                                            color: dockWidgetsLayout.isLight ? Qt.rgba(1, 1, 1, 0.86) : Qt.rgba(1, 1, 1, 0.09)
                                            border.width: 1
                                            border.color: dockWidgetsLayout.isLight ? Qt.rgba(0, 0, 0, 0.09) : Qt.rgba(1, 1, 1, 0.16)

                                            // Clock Preview
                                            Column {
                                                visible: pickerCard.wid === "clock"
                                                anchors.centerIn: parent
                                                spacing: 0

                                                Text {
                                                    anchors.horizontalCenter: parent.horizontalCenter
                                                    text: `${Time.hourStr}:${Time.minuteStr}`
                                                    color: Quiet.ink
                                                    font.pixelSize: 12
                                                    font.weight: Font.Bold
                                                }
                                                Text {
                                                    anchors.horizontalCenter: parent.horizontalCenter
                                                    text: Time.format(Tr.trCtx("ddd d", "date format"))
                                                    color: Quiet.dim
                                                    font.pixelSize: 11
                                                }
                                            }

                                            // App Widget Preview
                                            Row {
                                                id: appPreviewRow
                                                visible: pickerCard.isApp
                                                anchors.fill: parent
                                                anchors.leftMargin: 7
                                                anchors.rightMargin: 7
                                                spacing: 6

                                                readonly property var sample: WidgetHub.snapshots[pickerCard.wid] ?? WidgetHub.sampleSnapshot(pickerCard.wid)

                                                Image {
                                                    width: 18
                                                    height: 18
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    source: pickerCard.modelData.iconSource ?? ""
                                                    sourceSize: Qt.size(36, 36)
                                                    fillMode: Image.PreserveAspectFit
                                                    smooth: true
                                                }

                                                Column {
                                                    width: Math.max(40, parent.width - 28)
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    spacing: 0

                                                    Text {
                                                        width: parent.width
                                                        text: appPreviewRow.sample?.items?.[0]?.title
                                                            || WidgetHub.headlineFor(pickerCard.modelData.label, appPreviewRow.sample, pickerCard.modelData.label)
                                                        color: Quiet.ink
                                                        font.pixelSize: 11
                                                        font.weight: Font.DemiBold
                                                        elide: Text.ElideRight
                                                    }

                                                    Text {
                                                        width: parent.width
                                                        text: appPreviewRow.sample?.detail || pickerCard.modelData.appName
                                                        color: Quiet.dim
                                                        font.pixelSize: 11
                                                        elide: Text.ElideRight
                                                    }
                                                }
                                            }

                                            // Weather Preview
                                            Row {
                                                visible: pickerCard.wid === "weather"
                                                anchors.centerIn: parent
                                                spacing: 6

                                                Shape {
                                                    width: 15
                                                    height: 15
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        strokeColor: dockWidgetsLayout.isLight ? "#ea8800" : "#fbbf24"
                                                        fillColor: Qt.alpha(strokeColor, 0.24)
                                                        strokeWidth: 1.4
                                                        capStyle: ShapePath.RoundCap
                                                        PathSvg { path: "M7.5 4.6 A2.9 2.9 0 1 0 7.5 10.4 A2.9 2.9 0 1 0 7.5 4.6 Z M7.5 1.2 V2.5 M7.5 12.5 V13.8 M1.2 7.5 H2.5 M12.5 7.5 H13.8 M3.1 3.1 L4.0 4.0 M11.0 11.0 L11.9 11.9 M11.9 3.1 L11.0 4.0 M4.0 11.0 L3.1 11.9" }
                                                    }
                                                }

                                                Text {
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    text: dockWidgetsLayout.previewTempText()
                                                    color: Quiet.ink
                                                    font.pixelSize: Math.round(12 * dockWidgetsLayout.fScale)
                                                    font.weight: Font.Bold
                                                }
                                            }

                                            // CPU / RAM Sparkline Preview
                                            Item {
                                                visible: pickerCard.wid === "cpu_sparkline"
                                                anchors.fill: parent

                                                Text {
                                                    x: 7
                                                    y: 3
                                                    text: Quiet.dockSysMetric === "ram" ? "RAM" : "CPU"
                                                    color: Quiet.dim
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                }
                                                Text {
                                                    anchors.right: parent.right
                                                    anchors.rightMargin: 7
                                                    y: 3
                                                    text: Quiet.dockSysMetric === "ram" ? "42%" : "18%"
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.Bold
                                                }
                                                Shape {
                                                    anchors.left: parent.left
                                                    anchors.right: parent.right
                                                    anchors.bottom: parent.bottom
                                                    height: 19
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        strokeColor: Quiet.dockSysMetric === "ram"
                                                            ? (dockWidgetsLayout.isLight ? "#0284c7" : "#38bdf8")
                                                            : (dockWidgetsLayout.isLight ? "#059669" : "#34d399")
                                                        fillColor: Qt.alpha(strokeColor, 0.22)
                                                        strokeWidth: 1.5
                                                        capStyle: ShapePath.RoundCap
                                                        PathSvg { path: "M0 14 Q18 11 32 13 T64 7 T102 9 V19 H0 Z" }
                                                    }
                                                }
                                            }

                                            // Network Dual Sparkline Preview
                                            Item {
                                                visible: pickerCard.wid === "net_sparkline"
                                                anchors.fill: parent

                                                Text {
                                                    x: 6
                                                    y: 3
                                                    text: "↓4.2M"
                                                    color: dockWidgetsLayout.isLight ? "#0284c7" : "#38bdf8"
                                                    font.pixelSize: 11
                                                    font.weight: Font.Bold
                                                }
                                                Text {
                                                    anchors.right: parent.right
                                                    anchors.rightMargin: 6
                                                    y: 3
                                                    text: "↑820K"
                                                    color: dockWidgetsLayout.isLight ? "#4f46e5" : "#818cf8"
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                }
                                                Shape {
                                                    anchors.left: parent.left
                                                    anchors.right: parent.right
                                                    anchors.bottom: parent.bottom
                                                    height: 18
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        strokeColor: dockWidgetsLayout.isLight ? "#0284c7" : "#38bdf8"
                                                        fillColor: Qt.alpha(strokeColor, 0.20)
                                                        strokeWidth: 1.4
                                                        PathSvg { path: "M0 13 Q24 6 52 10 T114 5 V18 H0 Z" }
                                                    }
                                                    ShapePath {
                                                        strokeColor: dockWidgetsLayout.isLight ? "#6366f1" : "#818cf8"
                                                        fillColor: "transparent"
                                                        strokeWidth: 1.2
                                                        PathSvg { path: "M0 15 Q30 12 64 14 T114 11" }
                                                    }
                                                }
                                            }

                                            // Dot Progress Preview
                                            Item {
                                                id: dotPreviewTile
                                                visible: pickerCard.wid === "dot_progress"
                                                anchors.fill: parent

                                                readonly property real frac: {
                                                    const now = Time.date;
                                                    const y = now.getFullYear();
                                                    const m = now.getMonth();
                                                    const d = now.getDate();
                                                    if (Quiet.dockProgressMode === "month") {
                                                        const dim = new Date(y, m + 1, 0).getDate();
                                                        return Math.max(0, Math.min(1, ((d - 1) + (now.getHours() + now.getMinutes() / 60) / 24) / Math.max(1, dim)));
                                                    }
                                                    if (Quiet.dockProgressMode === "day")
                                                        return Math.max(0, Math.min(1, (now.getHours() * 60 + now.getMinutes()) / 1440));
                                                    const s = new Date(y, 0, 1).getTime();
                                                    const e = new Date(y + 1, 0, 1).getTime();
                                                    return Math.max(0, Math.min(1, (now.getTime() - s) / Math.max(1, e - s)));
                                                }
                                                readonly property int litDots: Math.round(frac * 24)

                                                Grid {
                                                    anchors.top: parent.top
                                                    anchors.topMargin: 5
                                                    anchors.horizontalCenter: parent.horizontalCenter
                                                    columns: 12
                                                    rows: 2
                                                    columnSpacing: 3
                                                    rowSpacing: 3
                                                    Repeater {
                                                        model: 24
                                                        delegate: Rectangle {
                                                            required property int index
                                                            width: 3.4
                                                            height: 3.4
                                                            radius: 1.7
                                                            color: Quiet.ink
                                                            opacity: index < dotPreviewTile.litDots ? 0.90 : 0.20
                                                        }
                                                    }
                                                }
                                                Text {
                                                    x: 7
                                                    anchors.bottom: parent.bottom
                                                    anchors.bottomMargin: 3
                                                    text: Quiet.dockProgressMode === "month"
                                                        ? Time.format("MMM")
                                                        : (Quiet.dockProgressMode === "day" ? Tr.tr("Day") : String(Time.date.getFullYear()))
                                                    color: Quiet.dim
                                                    font.pixelSize: 11
                                                    font.weight: Font.Medium
                                                }
                                                Text {
                                                    anchors.right: parent.right
                                                    anchors.rightMargin: 7
                                                    anchors.bottom: parent.bottom
                                                    anchors.bottomMargin: 3
                                                    text: `${Math.round(dotPreviewTile.frac * 100)}%`
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.Bold
                                                }
                                            }

                                            // Now Playing Preview
                                            Item {
                                                visible: pickerCard.wid === "now_playing"
                                                anchors.fill: parent

                                                Row {
                                                    anchors.fill: parent
                                                    anchors.leftMargin: 5
                                                    anchors.rightMargin: 5
                                                    spacing: 6

                                                    Rectangle {
                                                        width: 24
                                                        height: 24
                                                        radius: 5
                                                        anchors.verticalCenter: parent.verticalCenter
                                                        color: Qt.alpha(Quiet.accent, 0.22)
                                                        Shape {
                                                            anchors.centerIn: parent
                                                            width: 12
                                                            height: 12
                                                            preferredRendererType: Shape.CurveRenderer
                                                            ShapePath {
                                                                fillColor: "transparent"
                                                                strokeColor: Quiet.accent
                                                                strokeWidth: 1.4
                                                                capStyle: ShapePath.RoundCap
                                                                PathSvg { path: "M4.5 9.6 V3.2 L10.0 2.0 V8.4 M3.0 9.6 A1.5 1.5 0 1 0 4.5 9.6 M8.5 8.4 A1.5 1.5 0 1 0 10.0 8.4" }
                                                            }
                                                        }
                                                    }

                                                    Column {
                                                        width: 78
                                                        anchors.verticalCenter: parent.verticalCenter
                                                        Text {
                                                            width: parent.width
                                                            text: Players.active?.trackTitle || Tr.tr("Song Title")
                                                            color: Quiet.ink
                                                            font.pixelSize: 11
                                                            font.weight: Font.DemiBold
                                                            elide: Text.ElideRight
                                                        }
                                                        Text {
                                                            width: parent.width
                                                            text: Players.active?.trackArtist || Tr.tr("Artist")
                                                            color: Quiet.dim
                                                            font.pixelSize: 11
                                                            elide: Text.ElideRight
                                                        }
                                                    }

                                                    Row {
                                                        anchors.verticalCenter: parent.verticalCenter
                                                        spacing: 3
                                                        Shape {
                                                            width: 10
                                                            height: 10
                                                            anchors.verticalCenter: parent.verticalCenter
                                                            preferredRendererType: Shape.CurveRenderer
                                                            ShapePath {
                                                                fillColor: Quiet.dim
                                                                strokeColor: Quiet.dim
                                                                strokeWidth: 0.8
                                                                PathSvg { path: "M7.8 2.4 L3.8 5.0 L7.8 7.6 Z M2.4 2.5 V7.5" }
                                                            }
                                                        }
                                                        Rectangle {
                                                            width: 18
                                                            height: 18
                                                            radius: 9
                                                            color: Quiet.selected
                                                            Shape {
                                                                anchors.centerIn: parent
                                                                width: 9
                                                                height: 9
                                                                preferredRendererType: Shape.CurveRenderer
                                                                ShapePath {
                                                                    fillColor: Quiet.ink
                                                                    strokeColor: Quiet.ink
                                                                    strokeWidth: 0.6
                                                                    PathSvg { path: "M2.8 1.8 L7.4 4.5 L2.8 7.2 Z" }
                                                                }
                                                            }
                                                        }
                                                        Shape {
                                                            width: 10
                                                            height: 10
                                                            anchors.verticalCenter: parent.verticalCenter
                                                            preferredRendererType: Shape.CurveRenderer
                                                            ShapePath {
                                                                fillColor: Quiet.dim
                                                                strokeColor: Quiet.dim
                                                                strokeWidth: 0.8
                                                                PathSvg { path: "M2.2 2.4 L6.2 5.0 L2.2 7.6 Z M7.6 2.5 V7.5" }
                                                            }
                                                        }
                                                    }
                                                }

                                                Rectangle {
                                                    anchors.left: parent.left
                                                    anchors.bottom: parent.bottom
                                                    width: 92
                                                    height: 2
                                                    color: Quiet.accent
                                                }
                                            }

                                            // Pomodoro Preview
                                            Row {
                                                visible: pickerCard.wid === "pomodoro"
                                                anchors.centerIn: parent
                                                spacing: 6

                                                Text {
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    text: `${String(Quiet.dockPomodoroMinutes).padStart(2, "0")}:00`
                                                    color: Quiet.ink
                                                    font.pixelSize: 12
                                                    font.weight: Font.Bold
                                                }
                                                Rectangle {
                                                    width: 19
                                                    height: 19
                                                    radius: 9.5
                                                    anchors.verticalCenter: parent.verticalCenter
                                                    color: Quiet.accent
                                                    Shape {
                                                        anchors.centerIn: parent
                                                        width: 10
                                                        height: 10
                                                        preferredRendererType: Shape.CurveRenderer
                                                        ShapePath {
                                                            fillColor: "#ffffff"
                                                            strokeColor: "#ffffff"
                                                            strokeWidth: 0.7
                                                            PathSvg { path: "M3.5 2.2 L8.0 5.0 L3.5 7.8 Z" }
                                                        }
                                                    }
                                                }
                                            }

                                            // Quick Actions Preview
                                            Row {
                                                visible: pickerCard.wid === "quick_actions"
                                                anchors.centerIn: parent
                                                spacing: 8

                                                Shape {
                                                    width: 13
                                                    height: 13
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        fillColor: "transparent"
                                                        strokeColor: Quiet.ink
                                                        strokeWidth: 1.4
                                                        capStyle: ShapePath.RoundCap
                                                        PathSvg { path: "M3.8 1.6 V9.4 H11.4 M1.6 3.8 H9.0 V11.4" }
                                                    }
                                                }
                                                Shape {
                                                    width: 13
                                                    height: 13
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        fillColor: "transparent"
                                                        strokeColor: Quiet.ink
                                                        strokeWidth: 1.4
                                                        capStyle: ShapePath.RoundCap
                                                        joinStyle: ShapePath.RoundJoin
                                                        PathSvg { path: "M3.4 6.2 H9.6 V11.2 H3.4 Z M4.6 6.2 V4.4 A1.9 1.9 0 0 1 8.4 4.4 V6.2" }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Title + Dual Surface Placement Row (Desktop & Dock)
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 4

                                        Text {
                                            Layout.fillWidth: true
                                            text: pickerCard.modelData.label
                                            color: Quiet.ink
                                            font.pixelSize: Math.round(11.8 * dockWidgetsLayout.fScale)
                                            font.weight: Font.DemiBold
                                            elide: Text.ElideRight
                                        }

                                        Row {
                                            visible: pickerCard.added && Quiet.activeDockWidgets.length > 1
                                            spacing: 2

                                            QuietButton {
                                                implicitWidth: 20
                                                implicitHeight: 22
                                                padding: 0
                                                cornerRadius: 10
                                                enabled: pickerCard.activeIndex > 0
                                                opacity: enabled ? 0.88 : 0.25
                                                onClicked: Quiet.moveDockWidget(pickerCard.wid, -1)
                                                contentItem: Item {
                                                    Shape {
                                                        anchors.centerIn: parent
                                                        width: 12
                                                        height: 12
                                                        preferredRendererType: Shape.CurveRenderer
                                                        ShapePath {
                                                            fillColor: "transparent"
                                                            strokeColor: Quiet.ink
                                                            strokeWidth: 1.5
                                                            capStyle: ShapePath.RoundCap
                                                            joinStyle: ShapePath.RoundJoin
                                                            PathSvg { path: "M8.0 3.2 L4.4 6.0 L8.0 8.8" }
                                                        }
                                                    }
                                                }
                                            }

                                            QuietButton {
                                                implicitWidth: 20
                                                implicitHeight: 22
                                                padding: 0
                                                cornerRadius: 10
                                                enabled: pickerCard.activeIndex >= 0 && pickerCard.activeIndex < Quiet.activeDockWidgets.length - 1
                                                opacity: enabled ? 0.88 : 0.25
                                                onClicked: Quiet.moveDockWidget(pickerCard.wid, 1)
                                                contentItem: Item {
                                                    Shape {
                                                        anchors.centerIn: parent
                                                        width: 12
                                                        height: 12
                                                        preferredRendererType: Shape.CurveRenderer
                                                        ShapePath {
                                                            fillColor: "transparent"
                                                            strokeColor: Quiet.ink
                                                            strokeWidth: 1.5
                                                            capStyle: ShapePath.RoundCap
                                                            joinStyle: ShapePath.RoundJoin
                                                            PathSvg { path: "M4.4 3.2 L8.0 6.0 L4.4 8.8" }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        QuietButton {
                                            implicitHeight: 23
                                            leftPadding: 8
                                            rightPadding: 8
                                            cornerRadius: 11.5
                                            highlighted: pickerCard.onDesktop
                                            onClicked: WidgetHub.toggleOnDesktop(pickerCard.wid, "", dockWidgetsLayout.screenName)
                                            contentItem: Text {
                                                text: pickerCard.onDesktop ? Tr.tr("✓ Desktop") : Tr.tr("+ Desktop")
                                                color: pickerCard.onDesktop ? Quiet.accent : Quiet.dim
                                                font.pixelSize: Math.max(11, Math.round(10.2 * dockWidgetsLayout.fScale))
                                                font.weight: Font.DemiBold
                                                horizontalAlignment: Text.AlignHCenter
                                                verticalAlignment: Text.AlignVCenter
                                            }
                                        }

                                        QuietButton {
                                            implicitHeight: 23
                                            leftPadding: 8
                                            rightPadding: 8
                                            cornerRadius: 11.5
                                            highlighted: !pickerCard.added
                                            onClicked: WidgetHub.toggleInDock(pickerCard.wid)
                                            TapHandler {
                                                acceptedButtons: Qt.RightButton
                                                onTapped: WidgetHub.toggleInDock(pickerCard.wid)
                                            }
                                            contentItem: Text {
                                                text: pickerCard.added ? Tr.tr("− Dock") : Tr.tr("+ Dock")
                                                color: pickerCard.added
                                                    ? (dockWidgetsLayout.isLight ? "#ff3b30" : "#ff453a")
                                                    : Quiet.accent
                                                font.pixelSize: Math.max(11, Math.round(10.2 * dockWidgetsLayout.fScale))
                                                font.weight: Font.DemiBold
                                                horizontalAlignment: Text.AlignHCenter
                                                verticalAlignment: Text.AlignVCenter
                                            }
                                        }
                                    }

                                    // Inline Parameter Controls (Weather: °C/°F + City)
                                    RowLayout {
                                        visible: pickerCard.wid === "weather"
                                        Layout.fillWidth: true
                                        spacing: 5

                                        Repeater {
                                            model: [
                                                { key: "c", label: "°C" },
                                                { key: "f", label: "°F" }
                                            ]
                                            delegate: QuietButton {
                                                required property var modelData
                                                implicitHeight: 24
                                                leftPadding: 7
                                                rightPadding: 7
                                                cornerRadius: 7
                                                highlighted: Quiet.dockWeatherUnit === modelData.key
                                                onClicked: Quiet.setDockWeatherUnit(modelData.key)
                                                contentItem: Text {
                                                    text: modelData.label
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                }
                                            }
                                        }

                                        TextField {
                                            id: cityField
                                            Layout.fillWidth: true
                                            implicitHeight: 24
                                            leftPadding: 7
                                            rightPadding: 7
                                            topPadding: 0
                                            bottomPadding: 0
                                            text: Quiet.dockWeatherLocation
                                            placeholderText: Weather.city || Tr.tr("Auto")
                                            placeholderTextColor: Quiet.dim
                                            color: Quiet.ink
                                            font.pixelSize: Math.round(11 * dockWidgetsLayout.fScale)
                                            verticalAlignment: TextInput.AlignVCenter
                                            background: Rectangle {
                                                radius: 7
                                                color: Quiet.field
                                                border.width: cityField.activeFocus ? 1 : 0
                                                border.color: Quiet.accent
                                            }
                                            onAccepted: Quiet.setDockWeatherLocation(text)
                                            onEditingFinished: Quiet.setDockWeatherLocation(text)
                                        }
                                    }

                                    // Inline Parameter Controls (CPU / Memory default metric)
                                    RowLayout {
                                        visible: pickerCard.wid === "cpu_sparkline"
                                        Layout.fillWidth: true
                                        spacing: 5

                                        Repeater {
                                            model: [
                                                { key: "cpu", label: "CPU" },
                                                { key: "ram", label: Tr.tr("Memory") }
                                            ]
                                            delegate: QuietButton {
                                                required property var modelData
                                                Layout.fillWidth: true
                                                implicitHeight: 24
                                                cornerRadius: 7
                                                highlighted: Quiet.dockSysMetric === modelData.key
                                                onClicked: Quiet.setDockSysMetric(modelData.key)
                                                contentItem: Text {
                                                    text: modelData.label
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                    horizontalAlignment: Text.AlignHCenter
                                                    verticalAlignment: Text.AlignVCenter
                                                }
                                            }
                                        }
                                    }

                                    // Inline Parameter Controls (Dot Progress dimension)
                                    RowLayout {
                                        visible: pickerCard.wid === "dot_progress"
                                        Layout.fillWidth: true
                                        spacing: 4

                                        Repeater {
                                            model: [
                                                { key: "year", label: Tr.tr("Year") },
                                                { key: "month", label: Tr.tr("Month") },
                                                { key: "day", label: Tr.tr("Day") }
                                            ]
                                            delegate: QuietButton {
                                                required property var modelData
                                                Layout.fillWidth: true
                                                implicitHeight: 24
                                                cornerRadius: 7
                                                highlighted: Quiet.dockProgressMode === modelData.key
                                                onClicked: Quiet.setDockProgressMode(modelData.key)
                                                contentItem: Text {
                                                    text: modelData.label
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                    horizontalAlignment: Text.AlignHCenter
                                                    verticalAlignment: Text.AlignVCenter
                                                }
                                            }
                                        }
                                    }

                                    // Inline Parameter Controls (Focus Timer duration)
                                    RowLayout {
                                        visible: pickerCard.wid === "pomodoro"
                                        Layout.fillWidth: true
                                        spacing: 4

                                        Repeater {
                                            model: [15, 25, 45, 60]
                                            delegate: QuietButton {
                                                required property int modelData
                                                Layout.fillWidth: true
                                                implicitHeight: 24
                                                cornerRadius: 7
                                                highlighted: Quiet.dockPomodoroMinutes === modelData
                                                onClicked: Quiet.setDockPomodoroMinutes(modelData)
                                                contentItem: Text {
                                                    text: `${modelData}m`
                                                    color: Quiet.ink
                                                    font.pixelSize: 11
                                                    font.weight: Font.DemiBold
                                                    horizontalAlignment: Text.AlignHCenter
                                                    verticalAlignment: Text.AlignVCenter
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                Page {
                    id: weatherPopup
                    name: "weather"
                    spacing: 12

                    readonly property real fScale: GlobalConfig.appearance.font.scale
                    readonly property var todayFc: Weather.forecast?.length > 0 ? Weather.forecast[0] : null

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1

                            Text {
                                Layout.fillWidth: true
                                text: Weather.city || Quiet.dockWeatherLocation || Tr.tr("Weather")
                                color: Quiet.ink
                                font.pixelSize: Math.round(15 * weatherPopup.fScale)
                                font.weight: Font.Bold
                                elide: Text.ElideRight
                            }

                            Text {
                                Layout.fillWidth: true
                                text: Weather.description
                                color: Quiet.dim
                                font.pixelSize: Math.round(11.5 * weatherPopup.fScale)
                                elide: Text.ElideRight
                            }
                        }

                        Row {
                            spacing: 3
                            Repeater {
                                model: ["c", "f"]
                                delegate: QuietButton {
                                    required property string modelData
                                    implicitHeight: 24
                                    leftPadding: 8
                                    rightPadding: 8
                                    cornerRadius: 12
                                    highlighted: Quiet.dockWeatherUnit === modelData
                                    onClicked: Quiet.setDockWeatherUnit(modelData)
                                    contentItem: Text {
                                        text: modelData === "f" ? "°F" : "°C"
                                        color: Quiet.dockWeatherUnit === modelData ? Quiet.accentInk : Quiet.dim
                                        font.pixelSize: 11
                                        font.weight: Font.DemiBold
                                    }
                                }
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 12

                        Text {
                            text: WidgetHub.currentTempText(true)
                            color: Quiet.ink
                            font.pixelSize: Math.round(34 * weatherPopup.fScale)
                            font.weight: Font.DemiBold
                        }

                        Item { Layout.fillWidth: true }

                        Column {
                            visible: weatherPopup.todayFc !== null
                            spacing: 2

                            Text {
                                anchors.right: parent.right
                                text: weatherPopup.todayFc
                                    ? Tr.tr("H: %1  L: %2").arg(WidgetHub.formatTempValue(weatherPopup.todayFc.maxTempC, false)).arg(WidgetHub.formatTempValue(weatherPopup.todayFc.minTempC, false))
                                    : ""
                                color: Quiet.ink
                                font.pixelSize: Math.round(11.5 * weatherPopup.fScale)
                                font.weight: Font.Medium
                            }

                            Text {
                                anchors.right: parent.right
                                text: Weather.cc
                                    ? `${Tr.tr("Feels %1").arg(WidgetHub.formatTempValue(Weather.cc.feelsLikeC, false))} · ${Weather.humidity}% · ${Tr.tr("%1 km/h").arg(Math.round(Weather.windSpeed))}`
                                    : ""
                                color: Quiet.dim
                                font.pixelSize: Math.max(11, Math.round(10.5 * weatherPopup.fScale))
                            }
                        }
                    }

                    Separator { visible: (Weather.forecast?.length ?? 0) > 0 }

                    ColumnLayout {
                        visible: (Weather.forecast?.length ?? 0) > 0
                        Layout.fillWidth: true
                        spacing: 6

                        Repeater {
                            model: (Weather.forecast ?? []).slice(0, 5)
                            delegate: RowLayout {
                                id: fcRow
                                required property var modelData
                                required property int index

                                Layout.fillWidth: true
                                spacing: 8

                                Text {
                                    Layout.preferredWidth: 78
                                    text: fcRow.index === 0
                                        ? Tr.tr("Today")
                                        : Tr.formatDateTime(new Date(fcRow.modelData.date), Tr.trCtx("ddd, MMM d", "date format"))
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(12 * weatherPopup.fScale)
                                    font.weight: fcRow.index === 0 ? Font.DemiBold : Font.Normal
                                    elide: Text.ElideRight
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: Weather.getWeatherCondition(String(fcRow.modelData.weatherCode ?? 0))
                                    color: Quiet.dim
                                    font.pixelSize: Math.round(11 * weatherPopup.fScale)
                                    elide: Text.ElideRight
                                }

                                Text {
                                    text: `${WidgetHub.formatTempValue(fcRow.modelData.minTempC, false)} / ${WidgetHub.formatTempValue(fcRow.modelData.maxTempC, false)}`
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(12 * weatherPopup.fScale)
                                    font.weight: Font.DemiBold
                                }
                            }
                        }
                    }
                }

                Page {
                    id: sysStatsPopup
                    name: "sysstats"
                    spacing: 10

                    readonly property real fScale: GlobalConfig.appearance.font.scale
                    readonly property bool isLight: Quiet.barPalette.light
                    readonly property real memUsedGib: (Number(Memory.used) || 0) / (1024 * 1024)
                    readonly property real memTotalGib: Math.max(0.1, (Number(Memory.total) || 0) / (1024 * 1024))

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 6

                        Text {
                            Layout.fillWidth: true
                            text: Tr.tr("System Monitor")
                            color: Quiet.ink
                            font.pixelSize: Math.round(14 * sysStatsPopup.fScale)
                            font.weight: Font.DemiBold
                        }

                        Repeater {
                            model: [
                                { key: "cpu", label: "CPU" },
                                { key: "ram", label: "RAM" }
                            ]
                            delegate: QuietButton {
                                required property var modelData
                                implicitHeight: 24
                                leftPadding: 8
                                rightPadding: 8
                                cornerRadius: 12
                                highlighted: Quiet.dockSysMetric === modelData.key
                                onClicked: Quiet.setDockSysMetric(modelData.key)
                                contentItem: Text {
                                    text: modelData.label
                                    color: Quiet.dockSysMetric === modelData.key ? Quiet.accentInk : Quiet.dim
                                    font.pixelSize: 11
                                    font.weight: Font.DemiBold
                                }
                            }
                        }
                    }

                    // CPU Live Card
                    ClippingRectangle {
                        Layout.fillWidth: true
                        implicitHeight: 62
                        radius: Quiet.tileRadius
                        color: Quiet.field

                        Canvas {
                            readonly property int rev: WidgetHub.statsTickRev
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            height: 36
                            onRevChanged: requestPaint()
                            onWidthChanged: requestPaint()
                            onPaint: {
                                const ctx = getContext("2d");
                                ctx.clearRect(0, 0, width, height);
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.cpuHistory, 1.0,
                                    sysStatsPopup.isLight ? "#059669" : "#34d399",
                                    sysStatsPopup.isLight ? "5, 150, 105" : "52, 211, 153",
                                    0.24
                                );
                            }
                        }

                        RowLayout {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 9
                            Text {
                                text: "CPU"
                                color: Quiet.dim
                                font.pixelSize: 12
                                font.weight: Font.DemiBold
                            }
                            Item { Layout.fillWidth: true }
                            Text {
                                text: Cpu.temperature > 0
                                    ? `${Math.round(Cpu.temperature)}°C · ${Math.round(Cpu.percentage * 100)}%`
                                    : `${Math.round(Cpu.percentage * 100)}%`
                                color: Quiet.ink
                                font.pixelSize: 12
                                font.weight: Font.Bold
                            }
                        }
                    }

                    // Memory Live Card
                    ClippingRectangle {
                        Layout.fillWidth: true
                        implicitHeight: 62
                        radius: Quiet.tileRadius
                        color: Quiet.field

                        Canvas {
                            readonly property int rev: WidgetHub.statsTickRev
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            height: 36
                            onRevChanged: requestPaint()
                            onWidthChanged: requestPaint()
                            onPaint: {
                                const ctx = getContext("2d");
                                ctx.clearRect(0, 0, width, height);
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.memHistory, 1.0,
                                    sysStatsPopup.isLight ? "#0284c7" : "#38bdf8",
                                    sysStatsPopup.isLight ? "2, 132, 199" : "56, 189, 248",
                                    0.24
                                );
                            }
                        }

                        RowLayout {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 9
                            Text {
                                text: Tr.tr("Memory")
                                color: Quiet.dim
                                font.pixelSize: 12
                                font.weight: Font.DemiBold
                            }
                            Item { Layout.fillWidth: true }
                            Text {
                                text: `${sysStatsPopup.memUsedGib.toFixed(1)} / ${sysStatsPopup.memTotalGib.toFixed(0)} GiB · ${Math.round(Memory.percentage * 100)}%`
                                color: Quiet.ink
                                font.pixelSize: 12
                                font.weight: Font.Bold
                            }
                        }
                    }

                    // Network Live Card
                    ClippingRectangle {
                        Layout.fillWidth: true
                        implicitHeight: 62
                        radius: Quiet.tileRadius
                        color: Quiet.field

                        Canvas {
                            readonly property int rev: WidgetHub.statsTickRev
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            height: 36
                            onRevChanged: requestPaint()
                            onWidthChanged: requestPaint()
                            onPaint: {
                                const ctx = getContext("2d");
                                ctx.clearRect(0, 0, width, height);
                                let peak = 32768;
                                for (let i = 0; i < WidgetHub.rxHistory.length; ++i)
                                    peak = Math.max(peak, WidgetHub.rxHistory[i] || 0, WidgetHub.txHistory[i] || 0);
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.txHistory, peak,
                                    sysStatsPopup.isLight ? "#6366f1" : "#818cf8",
                                    sysStatsPopup.isLight ? "99, 102, 241" : "129, 140, 248",
                                    0.18
                                );
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.rxHistory, peak,
                                    sysStatsPopup.isLight ? "#0284c7" : "#38bdf8",
                                    sysStatsPopup.isLight ? "2, 132, 199" : "56, 189, 248",
                                    0.24
                                );
                            }
                        }

                        RowLayout {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 9
                            Text {
                                text: Tr.tr("Network")
                                color: Quiet.dim
                                font.pixelSize: 12
                                font.weight: Font.DemiBold
                            }
                            Item { Layout.fillWidth: true }
                            Text {
                                text: `↓ ${WidgetHub.formatRate(NetworkUsage.downloadSpeed)}/s   ↑ ${WidgetHub.formatRate(NetworkUsage.uploadSpeed)}/s`
                                color: Quiet.ink
                                font.pixelSize: 12
                                font.weight: Font.Bold
                            }
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Open Activity Monitor")
                        drawing: "M1.8 11.8 L5.2 8.2 L8.2 9.8 L11.6 4.8 L14.2 6.4"
                        onClicked: {
                            root.page = "";
                            Quiet.activate("com.yuos.Monitor");
                        }
                    }
                }

                Page {
                    name: "overview"

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 14

                        MonthCalendar {
                            id: calendar

                            animated: root.settled
                            Layout.preferredWidth: 260
                            Layout.alignment: Qt.AlignTop
                        }

                        Rectangle {
                            width: 1
                            Layout.fillHeight: true
                            color: Quiet.line
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            spacing: 12

                            Item {
                                visible: !mediaCard.hasPlayer
                                Layout.fillHeight: true
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2
                                Text {
                                    Layout.fillWidth: true
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(28 * GlobalConfig.appearance.font.scale)
                                    font.weight: Font.DemiBold
                                    horizontalAlignment: mediaCard.hasPlayer ? Text.AlignLeft : Text.AlignHCenter
                                    elide: Text.ElideRight
                                    text: Time.time(Time.date)
                                }
                                Text {
                                    Layout.fillWidth: true
                                    color: Quiet.dim
                                    font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                                    horizontalAlignment: mediaCard.hasPlayer ? Text.AlignLeft : Text.AlignHCenter
                                    elide: Text.ElideRight
                                    text: Time.format(Tr.trCtx("dddd, MMMM d", "date format"))
                                }
                            }

                            Item {
                                visible: !mediaCard.hasPlayer
                                Layout.fillHeight: true
                            }

                            Rectangle {
                                id: mediaCard

                                readonly property var player: Players.active
                                readonly property bool hasPlayer: player !== null
                                visible: hasPlayer
                                readonly property string artUrl: player ? Players.getArtUrl(player) : ""
                                readonly property real trackLength: (player && isFinite(player.length) && player.length > 0 && player.length < 2147483647) ? player.length : 0
                                readonly property bool hasLength: trackLength > 0
                                readonly property bool canSeekTrack: hasLength && Boolean(player?.canSeek && player?.positionSupported)
                                property bool seeking: false
                                property real seekFraction: 0
                                readonly property real displayFraction: {
                                    if (seeking)
                                        return seekFraction;
                                    if (!hasLength || !player)
                                        return 0;
                                    return Math.max(0, Math.min(1, (player.position || 0) / trackLength));
                                }

                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                Layout.minimumHeight: 164
                                radius: Quiet.tileRadius
                                color: Quiet.field

                                Timer {
                                    running: root.opened && root.displayedPage === "overview" && (mediaCard.player?.isPlaying ?? false)
                                    interval: 1000
                                    triggeredOnStart: true
                                    repeat: true
                                    onTriggered: mediaCard.player?.positionChanged()
                                }

                                ColumnLayout {
                                    anchors.fill: parent
                                    anchors.margins: 12
                                    spacing: 10

                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 10

                                        ClippingRectangle {
                                            Layout.preferredWidth: 46
                                            Layout.preferredHeight: 46
                                            Layout.alignment: Qt.AlignTop
                                            radius: 9
                                            antialiasing: true
                                            color: Quiet.selected

                                            Image {
                                                id: mediaArt
                                                anchors.fill: parent
                                                source: mediaCard.artUrl
                                                fillMode: Image.PreserveAspectCrop
                                                asynchronous: true
                                                visible: status === Image.Ready
                                            }

                                            Shape {
                                                visible: mediaArt.status !== Image.Ready
                                                anchors.centerIn: parent
                                                width: 16
                                                height: 16
                                                scale: 1.15
                                                preferredRendererType: Shape.CurveRenderer
                                                ShapePath {
                                                    strokeColor: Quiet.dim
                                                    strokeWidth: 1.5
                                                    capStyle: ShapePath.RoundCap
                                                    joinStyle: ShapePath.RoundJoin
                                                    fillColor: "transparent"
                                                    PathSvg { path: "M6.5 13.2 V4.4 L13.8 2.8 V11.4 M4.6 13.2 A1.9 1.9 0 1 0 6.5 13.2 M11.9 11.4 A1.9 1.9 0 1 0 13.8 11.4" }
                                                }
                                            }

                                            Rectangle {
                                                anchors.fill: parent
                                                radius: 9
                                                color: "transparent"
                                                border.width: 1
                                                border.color: Quiet.line
                                            }
                                        }

                                        ColumnLayout {
                                            Layout.fillWidth: true
                                            Layout.alignment: Qt.AlignVCenter
                                            spacing: 3

                                            Text {
                                                Layout.fillWidth: true
                                                text: mediaCard.player?.trackTitle || mediaCard.player?.identity || ""
                                                color: Quiet.ink
                                                font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                                                font.weight: Font.DemiBold
                                                lineHeight: 1.18
                                                wrapMode: Text.Wrap
                                                maximumLineCount: 2
                                                elide: Text.ElideRight
                                                textFormat: Text.PlainText
                                            }

                                            Text {
                                                Layout.fillWidth: true
                                                visible: text.length > 0
                                                text: mediaCard.player?.trackArtist || (mediaCard.player?.trackTitle ? (mediaCard.player?.identity || "") : "")
                                                color: Quiet.dim
                                                font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                                elide: Text.ElideRight
                                                textFormat: Text.PlainText
                                            }
                                        }
                                    }

                                    Item { Layout.fillHeight: true }

                                    ColumnLayout {
                                        visible: mediaCard.hasPlayer
                                        Layout.fillWidth: true
                                        spacing: 4

                                        Item {
                                            id: seekBar
                                            Layout.fillWidth: true
                                            implicitHeight: 14

                                            Rectangle {
                                                id: seekTrack
                                                readonly property bool activeHover: mediaCard.canSeekTrack && (seekMouse.containsMouse || mediaCard.seeking)
                                                anchors.left: parent.left
                                                anchors.right: parent.right
                                                anchors.verticalCenter: parent.verticalCenter
                                                height: activeHover ? 6 : 4
                                                radius: height / 2
                                                color: Quiet.selected
                                                opacity: mediaCard.hasLength ? 1.0 : 0.45

                                                Behavior on height {
                                                    NumberAnimation {
                                                        duration: Motion.ms(120)
                                                        easing.type: Easing.OutCubic
                                                    }
                                                }

                                                Rectangle {
                                                    anchors.left: parent.left
                                                    anchors.top: parent.top
                                                    anchors.bottom: parent.bottom
                                                    width: Math.max(mediaCard.displayFraction > 0 ? parent.height : 0, Math.round(parent.width * mediaCard.displayFraction))
                                                    radius: parent.radius
                                                    color: Quiet.ink
                                                    opacity: mediaCard.hasLength ? 0.85 : 0
                                                }
                                            }

                                            MouseArea {
                                                id: seekMouse
                                                anchors.fill: parent
                                                hoverEnabled: true
                                                enabled: mediaCard.canSeekTrack
                                                cursorShape: mediaCard.canSeekTrack ? Qt.PointingHandCursor : Qt.ArrowCursor
                                                onPressed: mouse => {
                                                    mediaCard.seeking = true;
                                                    mediaCard.seekFraction = Math.max(0, Math.min(1, mouse.x / Math.max(1, width)));
                                                }
                                                onPositionChanged: mouse => {
                                                    if (pressed)
                                                        mediaCard.seekFraction = Math.max(0, Math.min(1, mouse.x / Math.max(1, width)));
                                                }
                                                onReleased: {
                                                    const active = mediaCard.player;
                                                    if (active && mediaCard.canSeekTrack)
                                                        active.position = mediaCard.seekFraction * mediaCard.trackLength;
                                                    mediaCard.seeking = false;
                                                }
                                                onCanceled: mediaCard.seeking = false
                                            }
                                        }

                                        RowLayout {
                                            Layout.fillWidth: true
                                            visible: mediaCard.hasLength

                                            Text {
                                                text: root.formatMediaTime(mediaCard.seeking
                                                    ? mediaCard.seekFraction * mediaCard.trackLength
                                                    : (mediaCard.player?.position ?? 0))
                                                color: Quiet.dim
                                                font.pixelSize: Math.max(11, Math.round(10 * GlobalConfig.appearance.font.scale))
                                                textFormat: Text.PlainText
                                            }
                                            Item { Layout.fillWidth: true }
                                            Text {
                                                text: root.formatMediaTime(mediaCard.trackLength)
                                                color: Quiet.dim
                                                font.pixelSize: Math.max(11, Math.round(10 * GlobalConfig.appearance.font.scale))
                                                textFormat: Text.PlainText
                                            }
                                        }
                                    }

                                    Row {
                                        Layout.alignment: Qt.AlignHCenter
                                        spacing: 16

                                        Repeater {
                                            model: ["previous", "toggle", "next"]
                                            delegate: Rectangle {
                                                id: mbtn

                                                required property string modelData
                                                readonly property bool primary: modelData === "toggle"
                                                readonly property bool playing: Players.active?.isPlaying ?? false
                                                readonly property bool btnEnabled: modelData === "previous"
                                                    ? (Players.active?.canGoPrevious ?? false)
                                                    : modelData === "next"
                                                        ? (Players.active?.canGoNext ?? false)
                                                        : Boolean(Players.active && (Players.active.canTogglePlaying || Players.active.canPlay || Players.active.canPause))
                                                readonly property string fillPath: modelData === "previous"
                                                    ? "M12.2 3.8 L6.2 8 L12.2 12.2 Z"
                                                    : modelData === "next"
                                                        ? "M3.8 3.8 L9.8 8 L3.8 12.2 Z"
                                                        : (playing ? "" : "M5.4 3.2 L12.6 8 L5.4 12.8 Z")
                                                readonly property string strokePath: modelData === "previous"
                                                    ? "M3.8 3.9 V12.1"
                                                    : modelData === "next"
                                                        ? "M12.2 3.9 V12.1"
                                                        : (playing ? "M5.5 3.6 V12.4 M10.5 3.6 V12.4" : "")
                                                readonly property real strokeWidth: primary ? 2.5 : 1.7
                                                readonly property color glyphColor: primary
                                                    ? (Quiet.light ? "#ffffff" : "#141416")
                                                    : Quiet.ink

                                                anchors.verticalCenter: parent.verticalCenter
                                                width: primary ? 38 : 32
                                                height: width
                                                radius: width / 2
                                                scale: !btnEnabled ? 1.0 : (mediaMouse.pressed ? 0.94 : (primary && mediaMouse.containsMouse ? 1.05 : 1.0))
                                                Accessible.name: modelData === "previous"
                                                    ? Tr.tr("Previous")
                                                    : modelData === "next"
                                                        ? Tr.tr("Next")
                                                        : (playing ? Tr.tr("Pause") : Tr.tr("Play"))
                                                color: {
                                                    if (primary) {
                                                        if (!btnEnabled)
                                                            return Qt.alpha(Quiet.ink, 0.14);
                                                        return mediaMouse.pressed ? Qt.alpha(Quiet.ink, 0.82) : Quiet.ink;
                                                    }
                                                    if (!btnEnabled)
                                                        return "transparent";
                                                    if (mediaMouse.pressed)
                                                        return Quiet.pressed;
                                                    if (mediaMouse.containsMouse)
                                                        return Quiet.selected;
                                                    return "transparent";
                                                }

                                                Behavior on color {
                                                    ColorAnimation {
                                                        duration: Motion.ms(140)
                                                        easing.type: Easing.OutCubic
                                                    }
                                                }
                                                Behavior on scale {
                                                    NumberAnimation {
                                                        duration: Motion.ms(120)
                                                        easing.type: Easing.OutCubic
                                                    }
                                                }

                                                Item {
                                                    anchors.centerIn: parent
                                                    width: 16
                                                    height: 16
                                                    scale: (mbtn.primary ? 15 : 14) / 16.0
                                                    opacity: mbtn.btnEnabled ? (mbtn.primary ? 1.0 : 0.88) : 0.28

                                                    Shape {
                                                        anchors.fill: parent
                                                        visible: mbtn.fillPath !== ""
                                                        preferredRendererType: Shape.CurveRenderer
                                                        ShapePath {
                                                            fillColor: mbtn.glyphColor
                                                            strokeColor: mbtn.glyphColor
                                                            strokeWidth: 1.0
                                                            capStyle: ShapePath.RoundCap
                                                            joinStyle: ShapePath.RoundJoin
                                                            PathSvg { path: mbtn.fillPath !== "" ? mbtn.fillPath : "M0 0" }
                                                        }
                                                    }

                                                    Shape {
                                                        anchors.fill: parent
                                                        visible: mbtn.strokePath !== ""
                                                        preferredRendererType: Shape.CurveRenderer
                                                        ShapePath {
                                                            fillColor: "transparent"
                                                            strokeColor: mbtn.glyphColor
                                                            strokeWidth: mbtn.strokeWidth
                                                            capStyle: ShapePath.RoundCap
                                                            joinStyle: ShapePath.RoundJoin
                                                            PathSvg { path: mbtn.strokePath !== "" ? mbtn.strokePath : "M0 0" }
                                                        }
                                                    }
                                                }

                                                MouseArea {
                                                    id: mediaMouse
                                                    anchors.fill: parent
                                                    hoverEnabled: true
                                                    enabled: mbtn.btnEnabled
                                                    cursorShape: mbtn.btnEnabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                                    onClicked: {
                                                        if (mbtn.modelData === "previous")
                                                            Players.previous();
                                                        else if (mbtn.modelData === "next")
                                                            Players.next();
                                                        else
                                                            Players.playPause();
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                Page {
                    id: notificationsPage

                    name: "notifications"
                    spacing: 8

                    PageHeader {
                        title: Tr.tr("Notifications")

                        QuietButton {
                            text: Tr.tr("History")
                            cornerRadius: 14
                            onClicked: root.page = "notificationhistory"
                        }
                        QuietButton {
                            visible: Notifs.notClosed.length > 0
                            text: Tr.tr("Clear all")
                            cornerRadius: 14
                            onClicked: root.clearNotifications()
                        }
                    }

                    Text {
                        visible: Notifs.notClosed.length === 0 || Notifs.unavailable
                        text: Notifs.unavailable ? Tr.tr("Notifications unavailable") : Tr.tr("No notifications")
                        color: Quiet.dim
                    }

                    Repeater {
                        id: open

                        model: ScriptModel {
                            values: root.visible && notificationsPage.visible ? [...Notifs.notClosed] : []
                        }

                        SwipeAway {
                            id: notification

                            required property NotifData modelData
                            required property int index
                            // It folds away behind the ones that follow.
                            property real fold: gone ? 0 : 1

                            outward: Quiet.barPosition === "left" ? -1 : 1
                            Layout.fillWidth: true
                            Layout.topMargin: -notificationsPage.spacing * (1 - fold)
                            implicitHeight: (entry.implicitHeight + (index > 0 ? 9 : 0)) * fold
                            clip: fold < 1
                            onFoldChanged: {
                                if (fold === 0)
                                    modelData.close();
                            }

                            Behavior on fold {
                                SequentialAnimation {
                                    PauseAnimation {
                                        duration: Motion.ms(90)
                                    }
                                    NumberAnimation {
                                        duration: Motion.ms(220)
                                        easing.type: Easing.InOutCubic
                                    }
                                }
                            }

                            Rectangle {
                                visible: notification.index > 0
                                width: parent.width
                                height: 1
                                color: Quiet.line
                            }

                            NotificationEntry {
                                id: entry

                                y: notification.index > 0 ? 9 : 0
                                width: parent.width
                                notif: notification.modelData
                                showTime: true
                                onOpened: root.page = ""
                                onDismissed: notification.leave()
                                onOptionsRequested: at => root.notificationMenu.openFor(notif.appName, at.x, at.y)
                            }
                        }
                    }
                }

                Page {
                    id: historyPage

                    name: "notificationhistory"
                    depth: 1
                    spacing: 8

                    PageHeader {
                        title: Tr.tr("History")
                        back: "notifications"
                    }

                    Text {
                        visible: !Notifs.historyLoading && !Notifs.history?.length
                        text: Notifs.history ? Tr.tr("No notifications") : Tr.tr("Notifications unavailable")
                        color: Quiet.dim
                    }

                    Repeater {
                        model: root.visible && historyPage.visible ? Notifs.history : []

                        delegate: ColumnLayout {
                            id: past

                            required property var modelData
                            required property int index
                            readonly property date time: new Date(modelData.time)
                            readonly property bool hidden: AppLock.hides(modelData.appId ?? "", modelData.appName)

                            Layout.fillWidth: true
                            spacing: 8

                            Separator { visible: past.index > 0 }
                            QuietNotification {
                                Layout.fillWidth: true
                                appName: past.modelData.appName
                                icon: Quiet.appIcon(past.modelData.appId ?? "", past.modelData.appName)
                                summary: past.hidden ? past.modelData.appName : past.modelData.summary
                                body: past.hidden ? "" : past.modelData.body
                                time: (past.time.toDateString() === Time.date.toDateString() ? ""
                                    : Tr.formatDateTime(past.time, "M/d ")) + Time.time(past.time)
                            }
                        }
                    }
                }

                Page {
                    name: "tray"

                    GridLayout {
                        columns: root.trayCols
                        columnSpacing: root.trayGridGap
                        rowSpacing: root.trayGridGap

                        Repeater {
                            model: Quiet.trayItems
                            delegate: ListRow {
                                id: trayButton

                                required property SystemTrayItem modelData
                                readonly property string labelText: modelData.tooltipTitle || modelData.title || modelData.id

                                Layout.fillWidth: false
                                implicitWidth: root.trayCellSize
                                implicitHeight: root.trayCellSize
                                padding: 0
                                Accessible.name: labelText
                                onHoveredChanged: {
                                    if (hovered && root.opened && root.displayedPage === "tray" && labelText !== "") {
                                        root.trayHoverOwner = trayButton;
                                        root.trayHoverLocalY = mapToItem(surface, 0, height / 2).y;
                                        root.trayHoverText = labelText;
                                    } else if (!hovered && root.trayHoverOwner === trayButton) {
                                        root.trayHoverOwner = null;
                                        root.trayHoverText = "";
                                    }
                                }
                                onClicked: {
                                    root.trayHoverText = "";
                                    if (modelData.onlyMenu) {
                                        root.openTrayMenu(modelData);
                                    } else {
                                        const id = `${modelData.id ?? ""}`;
                                        const title = `${modelData.title ?? ""}`;
                                        root.page = "";
                                        modelData.activate();
                                        Quiet.raiseWindow([id, title], "");
                                    }
                                }
                                contentItem: Item {
                                    IconImage {
                                        anchors.centerIn: parent
                                        implicitSize: 20
                                        source: Icons.getTrayIcon(trayButton.modelData.id, trayButton.modelData.icon)
                                    }
                                }
                                TapHandler {
                                    acceptedButtons: Qt.RightButton
                                    onTapped: root.openTrayMenu(trayButton.modelData)
                                }
                                TapHandler {
                                    acceptedButtons: Qt.MiddleButton
                                    onTapped: {
                                        root.page = "";
                                        trayButton.modelData.secondaryActivate();
                                    }
                                }
                            }
                        }
                    }
                }

                Page {
                    name: "traymenu"
                    depth: 1
                    spacing: 2

                    QsMenuOpener {
                        id: trayMenuOpener
                        menu: root.trayMenu
                    }

                    ListRow {
                        visible: root.trayMenus.length > 1
                        text: "‹  " + Tr.trCtx("Back", "button")
                        onClicked: root.trayMenus = root.trayMenus.slice(0, -1)
                        contentItem: Text {
                            text: parent.text
                            color: Quiet.dim
                            font: parent.font
                            textFormat: Text.PlainText
                        }
                    }

                    Repeater {
                        model: trayMenuOpener.children
                        delegate: Item {
                            id: trayEntry
                            required property QsMenuEntry modelData
                            Layout.fillWidth: true
                            implicitHeight: modelData.isSeparator ? 9 : trayEntryButton.implicitHeight

                            Rectangle {
                                visible: trayEntry.modelData.isSeparator
                                anchors.verticalCenter: parent.verticalCenter
                                width: parent.width
                                height: 1
                                color: Quiet.line
                            }

                            ListRow {
                                id: trayEntryButton
                                visible: !trayEntry.modelData.isSeparator
                                width: parent.width
                                enabled: trayEntry.modelData.enabled
                                onClicked: {
                                    const entry = trayEntry.modelData;
                                    if (entry.hasChildren) {
                                        root.trayMenus = [...root.trayMenus, entry];
                                    } else {
                                        root.page = "";
                                        entry.triggered();
                                    }
                                }
                                contentItem: RowLayout {
                                    spacing: 8
                                    Text {
                                        visible: trayEntry.modelData.checkState === Qt.Checked
                                        text: "✓"
                                        color: Quiet.ink
                                        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                                    }
                                    IconImage {
                                        visible: trayEntry.modelData.icon !== ""
                                        implicitSize: 16
                                        source: trayEntry.modelData.icon
                                    }
                                    Text {
                                        Layout.fillWidth: true
                                        text: trayEntry.modelData.text
                                        color: trayEntryButton.enabled ? Quiet.ink : Quiet.dim
                                        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                                        elide: Text.ElideRight
                                        textFormat: Text.PlainText
                                    }
                                    Text {
                                        visible: trayEntry.modelData.hasChildren
                                        text: "›"
                                        color: Quiet.dim
                                        font.pixelSize: Math.round(15 * GlobalConfig.appearance.font.scale)
                                    }
                                }
                            }
                        }
                    }
                }

                Page {
                    name: "power"

                    PinMenuItem {
                        label: Tr.tr("Lock")
                        shortcut: "Super+L"
                        drawing: "M5 7.2 V5.2 A3 3 0 0 1 11 5.2 V7.2 M3.8 7.2 H12.2 V13.4 H3.8 Z"
                        onClicked: {
                            root.page = "";
                            ScreenLock.request();
                        }
                    }
                    PinMenuItem {
                        visible: UserSwitch.others.length > 0
                        label: Tr.tr("Switch user")
                        drawing: "M6 8 A2.6 2.6 0 1 0 6 2.8 A2.6 2.6 0 0 0 6 8 M1.6 13.2 A4.5 4.5 0 0 1 10.4 13.2 M10.6 3 A2.6 2.6 0 0 1 10.6 7.8 M12.4 9.8 A4.5 4.5 0 0 1 14.4 13.2"
                        onClicked: root.page = "switch"
                    }
                    PinMenuItem {
                        label: Tr.tr("Log out")
                        drawing: "M9.5 3 H3.5 V13 H9.5 M6.8 8 H14 M11.4 5.2 L14.2 8 L11.4 10.8"
                        onClicked: root.page = "logout"
                    }

                    Separator {}

                    Repeater {
                        model: [
                            {
                                label: Tr.tr("Sleep"),
                                action: "suspend",
                                drawing: "M11.5 2.5 A5.5 5.5 0 1 0 13.5 11.5 A4.5 4.5 0 0 1 11.5 2.5 Z"
                            },
                            {
                                label: Tr.tr("Restart"),
                                action: "reboot",
                                drawing: "M13 8 A5 5 0 1 1 11.2 4.2 M11.4 1.6 V4.4 H8.6"
                            },
                            {
                                label: Tr.tr("Shut down"),
                                action: "poweroff",
                                drawing: "M8 1.8 V7.4 M4.6 4.2 A5.2 5.2 0 1 0 11.4 4.2"
                            }
                        ]
                        delegate: PinMenuItem {
                            required property var modelData

                            label: modelData.label
                            drawing: modelData.drawing
                            enabled: !Power.busy
                            onClicked: {
                                root.page = "";
                                Power.request(modelData.action);
                            }
                        }
                    }
                }

                Page {
                    name: "switch"
                    depth: 1
                    spacing: 0

                    Repeater {
                        model: UserSwitch.others
                        delegate: ListRow {
                            id: person
                            required property var modelData
                            implicitHeight: 42
                            Accessible.name: modelData.session ? Tr.tr("%1, signed in").arg(modelData.name) : modelData.name
                            onClicked: {
                                root.page = "";
                                UserSwitch.switchTo(modelData.uid);
                            }
                            contentItem: RowLayout {
                                spacing: 10
                                Rectangle {
                                    implicitWidth: 30
                                    implicitHeight: 30
                                    radius: width / 2
                                    color: "#ececed"
                                    Image {
                                        anchors.centerIn: parent
                                        width: person.modelData.avatar ? parent.width : 18
                                        height: width
                                        source: person.modelData.avatar.startsWith("/") ? `file://${person.modelData.avatar}`
                                            : person.modelData.avatar ? `file:///usr/share/yuos/avatars/${person.modelData.avatar}.png`
                                            : Quickshell.iconPath("yuos")
                                        sourceSize: Qt.size(64, 64)
                                        fillMode: Image.PreserveAspectFit
                                    }
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: person.modelData.name
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                }
                                Text {
                                    visible: !!person.modelData.session
                                    text: "✓"
                                    color: Quiet.ink
                                    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                                }
                            }
                        }
                    }
                    ListRow {
                        text: Tr.tr("Login screen")
                        onClicked: {
                            root.page = "";
                            UserSwitch.switchTo(0);
                        }
                        contentItem: Text {
                            leftPadding: 40
                            text: parent.text
                            color: Quiet.ink
                            font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                            textFormat: Text.PlainText
                            verticalAlignment: Text.AlignVCenter
                        }
                    }
                }

                Page {
                    name: "logout"
                    depth: 1
                    spacing: 12

                    Text {
                        Layout.fillWidth: true
                        color: Quiet.ink
                        font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                        lineHeight: 1.15
                        wrapMode: Text.WordWrap
                        text: Tr.tr("Save your work first. Logging out closes your apps and returns to the account picker.")
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        QuietAction {
                            text: Tr.tr("Cancel")
                            onClicked: root.page = "power"
                        }
                        QuietAction {
                            highlighted: true
                            text: Tr.tr("Log out")
                            // SHELL_LOGGED_OUT in the display host, which restarts the Shell after any other exit.
                            onClicked: Qt.exit(10)
                        }
                    }
                }

                Page {
                    name: "pin"

                    PinMenuItem {
                        readonly property bool newWindowAction: Quiet.dockWindows.has(root.pinId) && Quiet.supportsNewWindow(root.pinId)

                        label: newWindowAction ? Tr.tr("New window") : Quiet.title(root.pinId)
                        iconSource: root.pinId ? Quiet.icon(root.pinId).toString() : ""
                        onClicked: {
                            const id = root.pinId;
                            const openNew = newWindowAction;
                            root.page = "";
                            if (!id)
                                return;
                            if (openNew)
                                Quiet.launchNewWindow(id);
                            else
                                Quiet.activate(id);
                        }
                    }

                    PinMenuItem {
                        visible: root.pinId !== DesktopMenu.launchpad
                        label: Quiet.pins.includes(root.pinId)
                            ? Tr.tr("Unpin from panel")
                            : Tr.tr("Pin to panel")
                        drawing: Quiet.pins.includes(root.pinId)
                            ? "M2 2 L14 14 M9.5 2.5 L13.5 6.5 L12 8 L10.2 6.8 L7.5 9.5 M6.5 8.5 L4.5 7.5 L3.3 8.7 L7.3 12.7 L8.5 11.5 M5.3 10.7 L2.5 13.5"
                            : "M9.5 2.5 L13.5 6.5 L12 8 L10.2 6.8 L7.5 9.5 L8.5 11.5 L7.3 12.7 L5.2 10.6 L2.5 13.3 M5.2 10.6 L3.3 8.7 L4.5 7.5 L6.5 8.5 L9.2 5.8 L8 4 Z"
                        onClicked: {
                            Quiet.togglePin(root.pinId);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        visible: Quiet.dockWindows.has(root.pinId)
                        label: Tr.tr("Close window")
                        drawing: "M4 4 L12 12 M12 4 L4 12"
                        onClicked: {
                            const win = Quiet.dockWindows.get(root.pinId);
                            root.page = "";
                            if (win && typeof win.close === "function")
                                win.close();
                            else if (win && (win._hyprId || win.identifier))
                                Hypr.act("close", win._hyprId || win.identifier, "");
                        }
                    }
                }

                Page {
                    name: "bar"

                    PinMenuItem {
                        label: Tr.tr("Floating dock")
                        checked: Quiet.barFloating
                        drawing: "M2.5 10.5 H13.5 A2 2 0 0 1 13.5 13.5 H2.5 A2 2 0 0 1 2.5 10.5 Z"
                        onClicked: {
                            Quiet.setBarFloating(!Quiet.barFloating);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Liquid glass")
                        checked: Quiet.barLiquidGlass
                        drawing: "M8 2.2 C5.2 5.8 3.5 8 3.5 10 A4.5 4.5 0 0 0 12.5 10 C12.5 8 10.8 5.8 8 2.2 Z"
                        onClicked: {
                            Quiet.setBarLiquidGlass(!Quiet.barLiquidGlass);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Magnification")
                        checked: Quiet.barMagnify
                        drawing: "M7 3 A4 4 0 1 0 7 11 A4 4 0 1 0 7 3 Z M10.2 10.2 L13.5 13.5"
                        onClicked: {
                            Quiet.setBarMagnify(!Quiet.barMagnify);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Genie minimize")
                        checked: Quiet.barGenie
                        drawing: "M2.5 3 H13.5 L10 10.5 L9 13 H7 L6 10.5 Z"
                        onClicked: {
                            Quiet.setBarGenie(!Quiet.barGenie);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Dock widgets")
                        checked: Quiet.barDockWidgets
                        drawing: "M2.5 3.5 H7.2 V8.2 H2.5 Z M8.8 3.5 H13.5 V8.2 H8.8 Z M2.5 9.8 H13.5 V13 H2.5 Z"
                        onClicked: {
                            Quiet.setBarDockWidgets(!Quiet.barDockWidgets);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Customize widgets…")
                        drawing: "M8 2.8 V13.2 M2.8 8 H13.2"
                        onClicked: root.openDockWidgets("", root.pinX)
                    }

                    PinMenuItem {
                        label: Tr.tr("Auto-hide")
                        checked: Quiet.barAutoHide
                        drawing: "M3 12.5 H13 M8 3.5 V9.5 M5.5 7 L8 9.5 L10.5 7"
                        onClicked: {
                            Quiet.setBarAutoHide(!Quiet.barAutoHide);
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Quiet.barShowAllDisplays
                            ? Tr.tr("Show on main display only")
                            : Tr.tr("Show on all displays")
                        drawing: "M2.5 3.5 H7.2 V7.2 H2.5 Z M8.8 3.5 H13.5 V7.2 H8.8 Z M2.5 8.8 H7.2 V12.5 H2.5 Z M8.8 8.8 H13.5 V12.5 H8.8 Z"
                        onClicked: {
                            Quiet.setBarShowAllDisplays(!Quiet.barShowAllDisplays);
                            root.page = "";
                        }
                    }

                    Separator {}

                    PinMenuItem {
                        label: Tr.tr("Bottom")
                        checked: Quiet.barPosition === "bottom"
                        drawing: "M2.5 3 H13.5 V13 H2.5 Z M2.5 10 H13.5"
                        onClicked: {
                            Quiet.setBarPosition("bottom");
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Top")
                        checked: Quiet.barPosition === "top"
                        drawing: "M2.5 3 H13.5 V13 H2.5 Z M2.5 6 H13.5"
                        onClicked: {
                            Quiet.setBarPosition("top");
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Left")
                        checked: Quiet.barPosition === "left"
                        drawing: "M2.5 3 H13.5 V13 H2.5 Z M5.5 3 V13"
                        onClicked: {
                            Quiet.setBarPosition("left");
                            root.page = "";
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Right")
                        checked: Quiet.barPosition === "right"
                        drawing: "M2.5 3 H13.5 V13 H2.5 Z M10.5 3 V13"
                        onClicked: {
                            Quiet.setBarPosition("right");
                            root.page = "";
                        }
                    }

                    Separator {}

                    PinMenuItem {
                        label: Tr.tr("Activity Monitor")
                        drawing: "M1.5 8.5 H4.5 L6.2 5 L8.2 12 L10.2 3.5 L11.8 9.8 L13 8.5 H14.5"
                        onClicked: {
                            root.page = "";
                            DesktopMenu.launch(DesktopMenu.monitor);
                        }
                    }

                    PinMenuItem {
                        label: Tr.tr("Panel settings")
                        drawing: "M2.5 4.5 H13.5 M2.5 8 H13.5 M2.5 11.5 H13.5 M5.5 3 V6 M10.5 6.5 V9.5 M6.5 10 V13"
                        onClicked: root.settings("panel")
                    }
                }
            }
        }
    }

    // Pages lie on top of each other; one further in comes from the right.
    component Page: ColumnLayout {
        id: sheet

        required property string name
        property int depth
        readonly property bool current: root.displayedPage === name

        width: root.widthFor(name) - 2 * root.paddingFor(name)
        spacing: 0
        visible: current || opacity > 0
        enabled: current
        opacity: current ? 1 : 0
        // It keeps to the edge of the panel that stays in place, so a growing panel uncovers it.
        readonly property real rest: (scroll.width - width) * root.steady
        property real aside: current ? 0 : 26 * (depth - (root.shownPage?.depth ?? 0))

        x: rest + aside
        onCurrentChanged: {
            if (current)
                root.shownPage = sheet;
        }

        Behavior on opacity {
            id: fade

            enabled: root.settled
            SequentialAnimation {
                PauseAnimation {
                    duration: Motion.ms(fade.targetValue > 0 ? 60 : 0)
                }
                NumberAnimation {
                    duration: Motion.ms(fade.targetValue > 0 ? 190 : 80)
                }
            }
        }

        Behavior on aside {
            enabled: root.settled
            NumberAnimation {
                duration: Motion.ms(300)
                easing.type: Easing.OutCubic
            }
        }
    }

    component PageHeader: RowLayout {
        id: header

        required property string title
        property string back
        default property alias tools: tools.data

        Layout.fillWidth: true
        Layout.preferredHeight: 34
        spacing: 4

        QuietButton {
            visible: header.back !== ""
            implicitWidth: 26
            implicitHeight: 26
            cornerRadius: 13
            padding: 0
            Accessible.name: Tr.tr("Back")
            onClicked: root.page = header.back

            contentItem: Item {
                ControlIcon {
                    anchors.centerIn: parent
                    size: 13
                    weight: 1.8
                    drawing: "M10 3.5 L5.5 8 L10 12.5"
                }
            }
        }

        Text {
            Layout.fillWidth: true
            Layout.leftMargin: header.back === "" ? 0 : 2
            text: header.title
            color: Quiet.ink
            font.pixelSize: Math.round(13.5 * GlobalConfig.appearance.font.scale)
            font.weight: Font.DemiBold
            elide: Text.ElideRight
        }

        RowLayout {
            id: tools

            Layout.rightMargin: 4
            spacing: 2
        }
    }

    component Separator: Item {
        Layout.fillWidth: true
        implicitHeight: 9

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            x: root.menuPage ? 8 : 0
            width: parent.width - 2 * x
            height: 1
            color: Quiet.line
        }
    }

    component PinMenuItem: MenuRow {
        highlight: glide
    }

    // A row with content of its own, marked by the same highlight.
    component ListRow: QuietButton {
        id: entry

        Layout.fillWidth: true
        implicitHeight: 32
        topPadding: 0
        bottomPadding: 0
        leftPadding: 8
        rightPadding: 9
        suppressHoverBg: true
        cornerRadius: glide.radius
        onHoveredChanged: glide.hover(entry, hovered)
    }
}
