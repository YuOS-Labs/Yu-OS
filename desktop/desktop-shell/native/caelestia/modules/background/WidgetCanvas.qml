pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Shapes
import QtQuick.Controls.Basic
import Quickshell
import Quickshell.Io
import Quickshell.Widgets
import Caelestia
import Caelestia.I18n
import Caelestia.Services
import Caelestia.State
import qs.services

Item {
    id: root

    required property var screen
    property bool editing: false
    property bool galleryVisible: false
    property string selectedSource: "__all__"
    property string searchQuery: ""
    property var previewSizes: ({})
    property int activeDragCount: 0
    property string menuWidgetId: ""
    property real menuX: 0
    property real menuY: 0

    readonly property bool dragging: activeDragCount > 0
    readonly property var menuWidget: widgets.find(w => w.id === menuWidgetId) ?? null
    readonly property string menuWidgetKey: menuWidget ? WidgetHub.keyForDesktopEntry(menuWidget) : ""
    readonly property var menuWidgetMeta: menuWidgetKey ? WidgetHub.itemByKey(menuWidgetKey) : null
    readonly property bool menuOpen: menuWidgetId.length > 0 && menuWidget !== null
    readonly property var menuWidgetSizes: menuWidgetMeta?.sizes ?? ["small"]
    readonly property bool zhLocale: Qt.locale().name.startsWith("zh")
    readonly property string screenName: screen?.name ?? ""
    readonly property real widgetWidth: Math.max(1, Math.min(236, width - 24))
    readonly property color previewCardBg: Quiet.light ? "#ffffff" : "#1b202d"
    readonly property var savedWidgets: {
        const values = Quiet.widgetLayouts[screenName];
        return Array.isArray(values) ? values : [];
    }
    readonly property var widgets: savedWidgets.filter(widget => WidgetHub.isValidDesktopEntry(widget)).slice(0, 12)
    readonly property var gallerySources: WidgetHub.sources
    readonly property var filteredSources: {
        const q = searchQuery.trim().toLowerCase();
        if (!q)
            return gallerySources;
        const matched = [];
        for (const src of gallerySources) {
            const nameHit = src.name.toLowerCase().includes(q) || src.id.toLowerCase().includes(q);
            const list = nameHit
                ? src.widgets
                : src.widgets.filter(w => w.label.toLowerCase().includes(q) || w.widgetId.toLowerCase().includes(q));
            if (list.length > 0) {
                matched.push({
                    id: src.id,
                    name: src.name,
                    iconSource: src.iconSource,
                    widgets: list
                });
            }
        }
        return matched;
    }
    readonly property var sidebarEntries: [
        { id: "__all__", name: Tr.tr("All Widgets"), isAll: true, iconSource: "" },
        ...filteredSources.map(src => ({
            id: src.id,
            name: src.name,
            isAll: false,
            iconSource: src.iconSource
        }))
    ]
    readonly property string effectiveSource: {
        if (selectedSource === "__all__")
            return "__all__";
        return filteredSources.some(src => src.id === selectedSource) ? selectedSource : "__all__";
    }
    readonly property var previewItems: {
        if (effectiveSource === "__all__") {
            const all = [];
            for (const src of filteredSources) {
                for (const w of src.widgets)
                    all.push(w);
            }
            return all;
        }
        const chosen = filteredSources.find(src => src.id === effectiveSource);
        return chosen ? chosen.widgets : [];
    }

    function localizedText(map: var, fallback: string): string {
        return WidgetHub.localizedText(map, fallback);
    }

    function openContextMenu(widgetId: string, px: real, py: real): void {
        menuWidgetId = widgetId;
        menuX = Math.max(12, Math.min(width - 216, px));
        menuY = Math.max(12, Math.min(height - 260, py));
    }

    function closeContextMenu(): void {
        menuWidgetId = "";
    }

    function setWidgetSize(id: string, size: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.map(item =>
            item?.id === id ? Object.assign({}, item, { size }) : item
        ));
    }

    function selectedPreviewSize(item: var): string {
        const chosen = previewSizes[item.key];
        const sizes = item.sizes ?? ["small"];
        return (chosen && sizes.includes(chosen)) ? chosen : (sizes[0] ?? "small");
    }

    function setPreviewSize(key: string, size: string): void {
        const next = Object.assign({}, previewSizes);
        next[key] = size;
        previewSizes = next;
    }

    function queuePreviewSnapshots(): void {
        if (!galleryVisible)
            return;
        for (const item of previewItems) {
            if (item.kind === "app")
                WidgetHub.enqueueSnapshot(item.key, false);
        }
    }

    function cardRect(widget: var): var {
        const wkey = WidgetHub.keyForDesktopEntry(widget);
        const meta = WidgetHub.itemByKey(wkey);
        const sizes = meta?.sizes ?? ["small"];
        const size = (widget?.size && sizes.includes(widget.size)) ? widget.size : (sizes[0] ?? "small");
        const cardWidth = size === "small" ? widgetWidth : Math.min(484, width - 24);
        const cardHeight = wkey === "clock" || wkey === "quick_actions" ? 132
            : (wkey === "dot_progress" || wkey === "pomodoro") ? 168
            : widget?.kind !== "app" ? (size === "medium" ? 228 : 178)
            : size === "large" ? 340 : size === "medium" ? 244 : 204;
        return {
            x: Math.max(12, Math.min(width - cardWidth - 12, Number(widget?.x) || 24)),
            y: Math.max(72, Math.min(height - cardHeight - 12, Number(widget?.y) || 84)),
            width: cardWidth,
            height: cardHeight
        };
    }

    function addUnifiedWidget(key: string, size: string): void {
        WidgetHub.addToDesktop(key, size, screenName, width);
    }

    function removeWidget(id: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.filter(widget => widget?.id !== id));
    }

    function resizeWidget(id: string): void {
        const widget = savedWidgets.find(item => item?.id === id);
        if (!widget)
            return;
        const meta = WidgetHub.itemByKey(WidgetHub.keyForDesktopEntry(widget));
        const sizes = meta?.sizes ?? [];
        if (sizes.length < 2)
            return;
        const current = sizes.indexOf(widget.size ?? sizes[0]);
        const size = sizes[(current + 1 + sizes.length) % sizes.length];
        Quiet.saveWidgetLayout(screenName, savedWidgets.map(item =>
            item?.id === id ? Object.assign({}, item, { size }) : item
        ));
    }

    function moveWidget(id: string, x: real, y: real, itemWidth: real, itemHeight: real): void {
        const moved = savedWidgets.map(widget => widget?.id === id
            ? Object.assign({}, widget, {
                x: Math.max(12, Math.min(width - itemWidth - 12, Math.round(x))),
                y: Math.max(72, Math.min(height - itemHeight - 12, Math.round(y)))
            })
            : widget);
        Quiet.saveWidgetLayout(screenName, moved);
    }

    focus: galleryVisible || menuOpen
    Keys.onEscapePressed: {
        if (menuOpen) {
            closeContextMenu();
        } else if (galleryVisible && searchQuery.length > 0) {
            searchInput.text = "";
            searchQuery = "";
        } else if (galleryVisible) {
            galleryVisible = false;
        } else {
            editing = false;
        }
    }
    onGalleryVisibleChanged: {
        WidgetHub.previewActive = galleryVisible;
        if (galleryVisible) {
            closeContextMenu();
            WidgetHub.reloadCatalog();
            Qt.callLater(queuePreviewSnapshots);
        }
    }
    onPreviewItemsChanged: Qt.callLater(queuePreviewSnapshots)

    Repeater {
        model: root.widgets

        delegate: Item {
            id: widgetCard

            required property var modelData
            property bool dragActive: false
            readonly property string wkey: WidgetHub.keyForDesktopEntry(modelData)
            readonly property bool isApp: modelData.kind === "app"
            readonly property var appInfo: WidgetHub.itemByKey(wkey)
            readonly property var snapshot: isApp ? (WidgetHub.snapshots[wkey] ?? null) : null
            readonly property string snapshotError: isApp ? (WidgetHub.snapshotErrors[wkey] ?? "") : ""
            readonly property string cardLabel: appInfo?.label ?? wkey
            readonly property string appHeadline: snapshot
                ? WidgetHub.headlineFor(cardLabel, snapshot, appInfo?.appName ?? "")
                : (snapshotError ? Tr.tr("Unavailable") : Tr.tr("Loading..."))
            readonly property string appSubline: snapshot
                ? WidgetHub.sublineFor(cardLabel, snapshot)
                : snapshotError
            readonly property var availableActions: (snapshot?.actions ?? []).filter(action =>
                appInfo?.actions?.some(declared => declared.id === action.id) ?? false
            )
            readonly property string size: {
                const sizes = appInfo?.sizes ?? ["small"];
                return (modelData.size && sizes.includes(modelData.size)) ? modelData.size : (sizes[0] ?? "small");
            }
            readonly property var rect: root.cardRect(modelData)
            readonly property real savedX: rect.x
            readonly property real savedY: rect.y

            function invokeAction(action: var): void {
                if (isApp)
                    WidgetHub.invokeAppAction(modelData.appId, modelData.widgetId, action);
            }

            function openTarget(uri: string, home = false): void {
                if (isApp)
                    WidgetHub.openAppTarget(modelData.appId, modelData.widgetId, uri, home);
                else if (appInfo?.desktopId)
                    Quiet.activate(appInfo.desktopId);
            }

            x: savedX
            y: savedY
            width: rect.width
            height: rect.height
            z: drag.active ? 10 : 1
            scale: drag.active ? 1.02 : 1.0
            Component.onDestruction: {
                if (dragActive)
                    root.activeDragCount = Math.max(0, root.activeDragCount - 1);
            }

            Behavior on scale {
                NumberAnimation {
                    duration: 120
                    easing.type: Easing.OutCubic
                }
            }

            DragHandler {
                id: drag

                target: widgetCard
                enabled: !root.galleryVisible && !root.menuOpen
                acceptedButtons: Qt.LeftButton
                onActiveChanged: {
                    if (active && !widgetCard.dragActive) {
                        widgetCard.dragActive = true;
                        root.activeDragCount += 1;
                        root.closeContextMenu();
                    } else if (!active && widgetCard.dragActive) {
                        widgetCard.dragActive = false;
                        root.activeDragCount = Math.max(0, root.activeDragCount - 1);
                        root.moveWidget(widgetCard.modelData.id, widgetCard.x, widgetCard.y, widgetCard.width, widgetCard.height);
                    }
                }
            }

            Binding {
                target: widgetCard
                property: "x"
                value: widgetCard.savedX
                when: !drag.active
            }

            Binding {
                target: widgetCard
                property: "y"
                value: widgetCard.savedY
                when: !drag.active
            }

            RectangularShadow {
                anchors.fill: cardSurface
                radius: cardSurface.radius
                blur: drag.active ? 28 : 18
                spread: -4
                offset.y: drag.active ? 10 : 5
                color: Quiet.light ? Qt.alpha("#0a1630", drag.active ? 0.22 : 0.12) : Qt.rgba(0, 0, 0, drag.active ? 0.52 : 0.35)
            }

            Rectangle {
                id: cardSurface

                anchors.fill: parent
                radius: 18
                color: Quiet.panel
                border.width: (root.editing || drag.active || root.menuWidgetId === widgetCard.modelData.id) ? 2 : 1
                border.color: (root.editing || drag.active || root.menuWidgetId === widgetCard.modelData.id) ? Quiet.accent : Quiet.floatingLine
                clip: true

                // Background live sparkline canvas for CPU/Memory & Network desktop cards
                Canvas {
                    id: desktopCardSpark
                    visible: widgetCard.wkey === "cpu_sparkline" || widgetCard.wkey === "net_sparkline"
                    readonly property int rev: WidgetHub.statsTickRev
                    readonly property bool lightMode: Quiet.light
                    readonly property bool memMode: Quiet.dockSysMetric === "ram"
                    readonly property string sz: widgetCard.size

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    height: Math.round(parent.height * 0.52)

                    onRevChanged: requestPaint()
                    onLightModeChanged: requestPaint()
                    onMemModeChanged: requestPaint()
                    onSzChanged: requestPaint()
                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()

                    onPaint: {
                        const ctx = getContext("2d");
                        ctx.clearRect(0, 0, width, height);
                        if (widgetCard.wkey === "cpu_sparkline") {
                            if (widgetCard.size === "medium") {
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.memHistory, 1.0,
                                    Quiet.light ? "#0284c7" : "#38bdf8",
                                    Quiet.light ? "2, 132, 199" : "56, 189, 248",
                                    0.18
                                );
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.cpuHistory, 1.0,
                                    Quiet.light ? "#059669" : "#34d399",
                                    Quiet.light ? "5, 150, 105" : "52, 211, 153",
                                    0.26
                                );
                            } else if (Quiet.dockSysMetric === "ram") {
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.memHistory, 1.0,
                                    Quiet.light ? "#0284c7" : "#38bdf8",
                                    Quiet.light ? "2, 132, 199" : "56, 189, 248",
                                    0.26
                                );
                            } else {
                                WidgetHub.paintSmoothArea(
                                    ctx, width, height, WidgetHub.cpuHistory, 1.0,
                                    Quiet.light ? "#059669" : "#34d399",
                                    Quiet.light ? "5, 150, 105" : "52, 211, 153",
                                    0.26
                                );
                            }
                        } else if (widgetCard.wkey === "net_sparkline") {
                            let peak = 32768;
                            for (let i = 0; i < WidgetHub.rxHistory.length; ++i)
                                peak = Math.max(peak, WidgetHub.rxHistory[i] || 0, WidgetHub.txHistory[i] || 0);
                            WidgetHub.paintSmoothArea(
                                ctx, width, height, WidgetHub.txHistory, peak,
                                Quiet.light ? "#6366f1" : "#818cf8",
                                Quiet.light ? "99, 102, 241" : "129, 140, 248",
                                0.18
                            );
                            WidgetHub.paintSmoothArea(
                                ctx, width, height, WidgetHub.rxHistory, peak,
                                Quiet.light ? "#0284c7" : "#38bdf8",
                                Quiet.light ? "2, 132, 199" : "56, 189, 248",
                                0.26
                            );
                        }
                    }
                }

                MouseArea {
                    id: cardHitArea

                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    pressAndHoldInterval: 350
                    cursorShape: drag.active ? Qt.ClosedHandCursor : Qt.ArrowCursor
                    onPressed: mouse => {
                        if (mouse.button === Qt.RightButton) {
                            mouse.accepted = true;
                            root.openContextMenu(
                                widgetCard.modelData.id,
                                widgetCard.x + mouse.x,
                                widgetCard.y + mouse.y
                            );
                        } else if (root.menuOpen) {
                            root.closeContextMenu();
                        }
                    }
                    onPressAndHold: mouse => {
                        if (mouse.button === Qt.LeftButton && !drag.active)
                            root.editing = true;
                    }
                }

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 15
                    spacing: 5

                    // Unified Card Header
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 6

                        Image {
                            visible: !!(widgetCard.appInfo?.iconSource) && !widgetCard.appInfo?.isSystem
                            Layout.preferredWidth: 14
                            Layout.preferredHeight: 14
                            source: widgetCard.appInfo?.iconSource ?? ""
                            sourceSize: Qt.size(28, 28)
                            fillMode: Image.PreserveAspectFit
                            smooth: true
                        }

                        Shape {
                            visible: Boolean(widgetCard.appInfo?.isSystem && widgetCard.appInfo?.iconSvg)
                            Layout.preferredWidth: 14
                            Layout.preferredHeight: 14
                            preferredRendererType: Shape.CurveRenderer
                            ShapePath {
                                fillColor: "transparent"
                                strokeColor: Quiet.dim
                                strokeWidth: 1.4
                                capStyle: ShapePath.RoundCap
                                joinStyle: ShapePath.RoundJoin
                                PathSvg { path: widgetCard.appInfo?.iconSvg ?? "" }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            text: widgetCard.wkey === "weather"
                                ? (Weather.city || Quiet.dockWeatherLocation || Tr.tr("Weather"))
                                : widgetCard.cardLabel
                            color: Quiet.dim
                            font.pixelSize: 12
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            textFormat: Text.PlainText

                            MouseArea {
                                anchors.fill: parent
                                enabled: !!(widgetCard.appInfo?.desktopId) && !root.editing && !drag.active
                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                onClicked: widgetCard.openTarget("", true)
                            }
                        }

                        // Inline CPU/RAM toggle for small CPU card
                        Rectangle {
                            visible: widgetCard.wkey === "cpu_sparkline" && widgetCard.size === "small"
                            implicitWidth: cpuToggleLbl.implicitWidth + 12
                            implicitHeight: 20
                            radius: 10
                            color: Quiet.selected

                            Text {
                                id: cpuToggleLbl
                                anchors.centerIn: parent
                                text: Quiet.dockSysMetric === "ram" ? "RAM" : "CPU"
                                color: Quiet.ink
                                font.pixelSize: 10
                                font.weight: Font.DemiBold
                            }

                            MouseArea {
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: Quiet.setDockSysMetric(Quiet.dockSysMetric === "ram" ? "cpu" : "ram")
                            }
                        }
                    }

                    // 1. CLOCK / MEDIA / APP Primary Headline
                    Text {
                        visible: widgetCard.wkey === "clock" || widgetCard.wkey === "now_playing" || widgetCard.isApp
                        Layout.fillWidth: true
                        text: widgetCard.wkey === "clock"
                            ? `${Time.hourStr}:${Time.minuteStr}`
                            : widgetCard.wkey === "now_playing"
                                ? (Players.active?.trackTitle || Tr.tr("Nothing playing"))
                                : widgetCard.appHeadline
                        color: Quiet.ink
                        font.pixelSize: widgetCard.wkey === "clock" ? 34 : 17
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: widgetCard.wkey === "clock"
                            || (widgetCard.wkey === "now_playing" && !!Players.active)
                            || (widgetCard.isApp && widgetCard.appSubline.length > 0)
                        text: widgetCard.wkey === "clock"
                            ? Time.format("dddd, MMMM d")
                            : widgetCard.wkey === "now_playing"
                                ? (Players.active?.trackArtist || Players.active?.identity || "")
                                : widgetCard.appSubline
                        color: Quiet.dim
                        font.pixelSize: 12
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    // 2. WEATHER Desktop Body
                    ColumnLayout {
                        visible: widgetCard.wkey === "weather"
                        Layout.fillWidth: true
                        spacing: 4

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 10

                            Text {
                                text: WidgetHub.currentTempText(true)
                                color: Quiet.ink
                                font.pixelSize: 32
                                font.weight: Font.DemiBold
                                textFormat: Text.PlainText
                            }

                            Column {
                                Layout.fillWidth: true
                                spacing: 1

                                Text {
                                    width: parent.width
                                    text: Weather.description
                                    color: Quiet.ink
                                    font.pixelSize: 12.5
                                    font.weight: Font.Medium
                                    elide: Text.ElideRight
                                }

                                Text {
                                    width: parent.width
                                    visible: Weather.cc !== null && Weather.cc !== undefined
                                    text: Weather.cc
                                        ? `${Tr.tr("Feels")} ${WidgetHub.formatTempValue(Weather.cc.feelsLikeC, false)} · ${Weather.humidity}%`
                                        : ""
                                    color: Quiet.dim
                                    font.pixelSize: 11
                                    elide: Text.ElideRight
                                }
                            }
                        }

                        RowLayout {
                            visible: widgetCard.size === "medium" && (Weather.forecast?.length ?? 0) > 0
                            Layout.fillWidth: true
                            Layout.topMargin: 6
                            spacing: 6

                            Repeater {
                                model: (Weather.forecast ?? []).slice(0, 5)
                                delegate: Rectangle {
                                    id: deskFcCol
                                    required property var modelData
                                    required property int index

                                    Layout.fillWidth: true
                                    implicitHeight: 54
                                    radius: 10
                                    color: Quiet.field

                                    Column {
                                        anchors.centerIn: parent
                                        spacing: 2

                                        Text {
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            text: deskFcCol.index === 0 ? Tr.tr("Today") : Qt.formatDate(new Date(deskFcCol.modelData.date), "ddd")
                                            color: Quiet.dim
                                            font.pixelSize: 10
                                            font.weight: Font.Medium
                                        }

                                        Text {
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            text: WidgetHub.formatTempValue(deskFcCol.modelData.maxTempC, false)
                                            color: Quiet.ink
                                            font.pixelSize: 12
                                            font.weight: Font.Bold
                                        }

                                        Text {
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            text: WidgetHub.formatTempValue(deskFcCol.modelData.minTempC, false)
                                            color: Quiet.dim
                                            font.pixelSize: 10
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // 3. CPU & MEMORY Desktop Body
                    RowLayout {
                        visible: widgetCard.wkey === "cpu_sparkline"
                        Layout.fillWidth: true
                        spacing: 14

                        Column {
                            visible: widgetCard.size === "medium" || Quiet.dockSysMetric !== "ram"
                            spacing: 1

                            Text {
                                text: `${Math.round(Cpu.percentage * 100)}%`
                                color: Quiet.light ? "#059669" : "#34d399"
                                font.pixelSize: 26
                                font.weight: Font.Bold
                            }
                            Text {
                                text: Cpu.temperature > 0 ? `CPU · ${Math.round(Cpu.temperature)}°C` : "CPU"
                                color: Quiet.dim
                                font.pixelSize: 11
                            }
                        }

                        Column {
                            visible: widgetCard.size === "medium" || Quiet.dockSysMetric === "ram"
                            spacing: 1

                            Text {
                                text: `${Math.round(Memory.percentage * 100)}%`
                                color: Quiet.light ? "#0284c7" : "#38bdf8"
                                font.pixelSize: 26
                                font.weight: Font.Bold
                            }
                            Text {
                                text: `${((Number(Memory.used) || 0) / (1024 * 1024)).toFixed(1)} / ${Math.max(1, Math.round((Number(Memory.total) || 0) / (1024 * 1024)))} GiB`
                                color: Quiet.dim
                                font.pixelSize: 11
                            }
                        }
                    }

                    // 4. NETWORK Desktop Body
                    RowLayout {
                        visible: widgetCard.wkey === "net_sparkline"
                        Layout.fillWidth: true
                        spacing: 14

                        Column {
                            spacing: 1
                            Text {
                                text: `↓ ${WidgetHub.formatRate(NetworkUsage.downloadSpeed)}/s`
                                color: Quiet.light ? "#0284c7" : "#38bdf8"
                                font.pixelSize: widgetCard.size === "medium" ? 22 : 17
                                font.weight: Font.Bold
                            }
                            Text {
                                text: Tr.tr("Download")
                                color: Quiet.dim
                                font.pixelSize: 10.5
                            }
                        }

                        Column {
                            spacing: 1
                            Text {
                                text: `↑ ${WidgetHub.formatRate(NetworkUsage.uploadSpeed)}/s`
                                color: Quiet.light ? "#4f46e5" : "#818cf8"
                                font.pixelSize: widgetCard.size === "medium" ? 22 : 17
                                font.weight: Font.Bold
                            }
                            Text {
                                text: Tr.tr("Upload")
                                color: Quiet.dim
                                font.pixelSize: 10.5
                            }
                        }
                    }

                    // 5. DOT PROGRESS Desktop Body
                    ColumnLayout {
                        id: deskDotBody
                        visible: widgetCard.wkey === "dot_progress"
                        Layout.fillWidth: true
                        spacing: 8

                        readonly property var pstat: WidgetHub.progressStats()

                        Grid {
                            Layout.topMargin: 4
                            columns: 12
                            rows: 2
                            columnSpacing: 7
                            rowSpacing: 7

                            Repeater {
                                model: 24
                                delegate: Rectangle {
                                    required property int index
                                    width: 7
                                    height: 7
                                    radius: 3.5
                                    color: Quiet.ink
                                    opacity: index < (deskDotBody.pstat?.litDots ?? 0) ? 0.92 : 0.18
                                }
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6

                            Text {
                                text: `${deskDotBody.pstat?.percent ?? 0}%`
                                color: Quiet.ink
                                font.pixelSize: 22
                                font.weight: Font.Bold
                            }

                            Item { Layout.fillWidth: true }

                            Repeater {
                                model: [
                                    { key: "year", label: Tr.tr("Y") },
                                    { key: "month", label: Tr.tr("M") },
                                    { key: "day", label: Tr.tr("D") }
                                ]
                                delegate: Rectangle {
                                    required property var modelData
                                    width: 24
                                    height: 22
                                    radius: 7
                                    color: Quiet.dockProgressMode === modelData.key ? Quiet.accent : Quiet.selected

                                    Text {
                                        anchors.centerIn: parent
                                        text: modelData.label
                                        color: Quiet.dockProgressMode === modelData.key ? "#ffffff" : Quiet.ink
                                        font.pixelSize: 10
                                        font.weight: Font.DemiBold
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: Quiet.setDockProgressMode(modelData.key)
                                    }
                                }
                            }
                        }
                    }

                    // 6. POMODORO Desktop Body (shared live countdown with Dock)
                    ColumnLayout {
                        visible: widgetCard.wkey === "pomodoro"
                        Layout.fillWidth: true
                        spacing: 8

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 10

                            Text {
                                text: WidgetHub.formatPomo(WidgetHub.pomoRemaining)
                                color: Quiet.ink
                                font.pixelSize: 30
                                font.weight: Font.Bold
                            }

                            Item { Layout.fillWidth: true }

                            Rectangle {
                                width: 34
                                height: 34
                                radius: 17
                                color: WidgetHub.pomoRunning ? "#ff453a" : Quiet.accent

                                Shape {
                                    anchors.centerIn: parent
                                    width: 14
                                    height: 14
                                    preferredRendererType: Shape.CurveRenderer
                                    ShapePath {
                                        fillColor: WidgetHub.pomoRunning ? "transparent" : "#ffffff"
                                        strokeColor: "#ffffff"
                                        strokeWidth: WidgetHub.pomoRunning ? 2.0 : 0.8
                                        capStyle: ShapePath.RoundCap
                                        PathSvg {
                                            path: WidgetHub.pomoRunning
                                                ? "M4.5 3.0 V11.0 M9.5 3.0 V11.0"
                                                : "M4.5 2.8 L11.0 7.0 L4.5 11.2 Z"
                                        }
                                    }
                                }

                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: WidgetHub.togglePomodoro()
                                }
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 5

                            Repeater {
                                model: WidgetHub.pomoPresets
                                delegate: Rectangle {
                                    required property int modelData
                                    Layout.fillWidth: true
                                    implicitHeight: 24
                                    radius: 7
                                    color: Quiet.dockPomodoroMinutes === modelData ? Quiet.selected : Quiet.field

                                    Text {
                                        anchors.centerIn: parent
                                        text: `${modelData}m`
                                        color: Quiet.dockPomodoroMinutes === modelData ? Quiet.accent : Quiet.dim
                                        font.pixelSize: 10.5
                                        font.weight: Font.DemiBold
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: Quiet.setDockPomodoroMinutes(modelData)
                                    }
                                }
                            }
                        }
                    }

                    // 7. QUICK ACTIONS Desktop Body
                    RowLayout {
                        visible: widgetCard.wkey === "quick_actions"
                        Layout.fillWidth: true
                        Layout.topMargin: 6
                        spacing: 8

                        Repeater {
                            model: [
                                { id: "shot", label: Tr.tr("Capture"), svg: "M4.2 1.8 V10.2 H12.4 M1.8 4.2 H9.8 V12.4" },
                                { id: "lock", label: Tr.tr("Lock"), svg: "M3.8 6.8 H10.2 V12.0 H3.8 Z M5.0 6.8 V4.8 A2.0 2.0 0 0 1 9.0 4.8 V6.8" }
                            ]
                            delegate: Rectangle {
                                id: deskQaBtn
                                required property var modelData
                                Layout.fillWidth: true
                                implicitHeight: 62
                                radius: 12
                                color: deskQaMouse.containsMouse ? Quiet.selected : Quiet.field

                                Column {
                                    anchors.centerIn: parent
                                    spacing: 4

                                    Shape {
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        width: 16
                                        height: 16
                                        preferredRendererType: Shape.CurveRenderer
                                        ShapePath {
                                            fillColor: "transparent"
                                            strokeColor: Quiet.ink
                                            strokeWidth: 1.5
                                            capStyle: ShapePath.RoundCap
                                            joinStyle: ShapePath.RoundJoin
                                            PathSvg { path: deskQaBtn.modelData.svg }
                                        }
                                    }

                                    Text {
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        text: deskQaBtn.modelData.label
                                        color: Quiet.ink
                                        font.pixelSize: 11
                                        font.weight: Font.Medium
                                    }
                                }

                                MouseArea {
                                    id: deskQaMouse
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        if (deskQaBtn.modelData.id === "shot")
                                            ShellState.screenshotRequested();
                                        else
                                            ScreenLock.request();
                                    }
                                }
                            }
                        }
                    }

                    // 8. APP Widget Items List
                    Repeater {
                        model: widgetCard.isApp
                            ? (widgetCard.snapshot?.items ?? []).slice(
                                0,
                                widgetCard.size === "large" ? 7 : widgetCard.size === "medium" ? 4 : 3
                            )
                            : []

                        delegate: RowLayout {
                            id: liveItemRow

                            required property var modelData

                            Layout.fillWidth: true
                            spacing: 8

                            Text {
                                Layout.fillWidth: true
                                text: liveItemRow.modelData.title ?? ""
                                color: Quiet.ink
                                font.pixelSize: 12
                                elide: Text.ElideRight
                                textFormat: Text.PlainText

                                MouseArea {
                                    anchors.fill: parent
                                    enabled: typeof liveItemRow.modelData.link === "string" && !root.editing && !drag.active
                                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                    onClicked: widgetCard.openTarget(liveItemRow.modelData.link)
                                }
                            }

                            Text {
                                visible: !!liveItemRow.modelData.detail
                                Layout.maximumWidth: parent.width * 0.52
                                text: liveItemRow.modelData.detail ?? ""
                                color: Quiet.dim
                                font.pixelSize: 11
                                elide: Text.ElideRight
                                horizontalAlignment: Text.AlignRight
                                textFormat: Text.PlainText
                            }
                        }
                    }

                    Item {
                        Layout.fillHeight: true
                    }

                    RowLayout {
                        visible: widgetCard.wkey === "now_playing" && !!Players.active
                        spacing: 8
                        Layout.fillWidth: true

                        Repeater {
                            model: 3

                            delegate: Rectangle {
                                required property int index

                                Layout.fillWidth: true
                                implicitHeight: 26
                                radius: 8
                                color: Quiet.selected

                                Text {
                                    anchors.centerIn: parent
                                    text: index === 0
                                        ? Tr.tr("Previous")
                                        : index === 1
                                            ? (Players.active?.isPlaying ? Tr.tr("Pause") : Tr.tr("Play"))
                                            : Tr.tr("Next")
                                    color: Quiet.ink
                                    font.pixelSize: 11
                                }

                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        if (index === 0)
                                            Players.previous();
                                        else if (index === 1)
                                            Players.playPause();
                                        else
                                            Players.next();
                                    }
                                }
                            }
                        }
                    }

                    RowLayout {
                        visible: widgetCard.isApp && widgetCard.availableActions.length > 0
                        spacing: 6
                        Layout.fillWidth: true

                        Repeater {
                            model: widgetCard.availableActions

                            delegate: Rectangle {
                                id: cardActionBtn

                                required property var modelData
                                readonly property var declaration: widgetCard.appInfo?.actions?.find(
                                    action => action.id === modelData.id
                                )

                                Layout.fillWidth: true
                                implicitHeight: 26
                                radius: 8
                                color: Quiet.selected

                                Text {
                                    anchors.fill: parent
                                    anchors.leftMargin: 6
                                    anchors.rightMargin: 6
                                    text: root.localizedText(cardActionBtn.declaration?.label, cardActionBtn.modelData.id)
                                    color: Quiet.ink
                                    font.pixelSize: 11
                                    elide: Text.ElideRight
                                    horizontalAlignment: Text.AlignHCenter
                                    verticalAlignment: Text.AlignVCenter
                                    textFormat: Text.PlainText
                                }

                                MouseArea {
                                    anchors.fill: parent
                                    enabled: !drag.active
                                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                    onClicked: widgetCard.invokeAction(cardActionBtn.modelData)
                                }
                            }
                        }
                    }
                }
            }

            Rectangle {
                visible: root.editing
                x: -6
                y: -6
                width: 24
                height: 24
                radius: 12
                color: Quiet.panel
                border.width: 1
                border.color: Quiet.floatingLine

                Text {
                    anchors.centerIn: parent
                    anchors.verticalCenterOffset: -1
                    text: "−"
                    color: Quiet.ink
                    font.pixelSize: 16
                    font.weight: Font.Bold
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.removeWidget(widgetCard.modelData.id)
                }
            }

            Rectangle {
                visible: root.editing && (widgetCard.appInfo?.sizes?.length ?? 0) > 1
                anchors.top: parent.top
                anchors.right: parent.right
                anchors.margins: 6
                width: 52
                height: 22
                radius: 11
                color: Quiet.pressed

                Text {
                    anchors.centerIn: parent
                    text: widgetCard.size
                    color: Quiet.ink
                    font.pixelSize: 10
                    font.weight: Font.Medium
                    textFormat: Text.PlainText
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.resizeWidget(widgetCard.modelData.id)
                }
            }
        }
    }

    Item {
        id: widgetContextMenu

        visible: root.menuOpen
        z: 30
        x: root.menuX
        y: root.menuY
        width: 196
        height: widgetMenuColumn.implicitHeight + 10

        RectangularShadow {
            anchors.fill: widgetMenuBg
            radius: widgetMenuBg.radius
            blur: 24
            spread: -4
            offset.y: 8
            color: Quiet.light ? Qt.alpha("#0a1630", 0.2) : Qt.rgba(0, 0, 0, 0.55)
        }

        Rectangle {
            id: widgetMenuBg

            anchors.fill: parent
            radius: 11
            color: Quiet.panel
            border.width: 1
            border.color: Quiet.floatingLine

            MouseArea {
                anchors.fill: parent
            }

            Column {
                id: widgetMenuColumn

                anchors.fill: parent
                anchors.margins: 5
                spacing: 2

                Rectangle {
                    width: parent.width
                    height: 30
                    radius: 6
                    color: editMenuMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: root.editing ? Tr.tr("Done Editing") : Tr.tr("Edit Widgets")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: editMenuMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            root.editing = !root.editing;
                            root.closeContextMenu();
                        }
                    }
                }

                Rectangle {
                    width: parent.width
                    height: 30
                    radius: 6
                    color: addMenuMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: Tr.tr("Add Widgets...")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: addMenuMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            root.closeContextMenu();
                            root.galleryVisible = true;
                            root.forceActiveFocus();
                        }
                    }
                }

                Rectangle {
                    visible: root.menuWidgetSizes.length > 1
                    width: parent.width - 12
                    anchors.horizontalCenter: parent.horizontalCenter
                    height: 1
                    color: Quiet.line
                }

                Repeater {
                    model: root.menuWidgetSizes.length > 1 ? root.menuWidgetSizes : []

                    delegate: Rectangle {
                        id: menuSizeRow

                        required property string modelData
                        readonly property bool isCurrent: (root.menuWidget?.size ?? "small") === modelData
                        readonly property string sizeTitle: modelData === "large"
                            ? Tr.tr("Large")
                            : (modelData === "medium" ? Tr.tr("Medium") : Tr.tr("Small"))

                        width: widgetMenuColumn.width
                        height: 30
                        radius: 6
                        color: menuSizeMouse.containsMouse ? Quiet.selected : "transparent"

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 10
                            anchors.rightMargin: 10
                            spacing: 6

                            Text {
                                Layout.fillWidth: true
                                text: menuSizeRow.sizeTitle
                                color: Quiet.ink
                                font.pixelSize: 13
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                            }

                            Text {
                                visible: menuSizeRow.isCurrent
                                text: "✓"
                                color: Quiet.accent
                                font.pixelSize: 13
                                font.weight: Font.DemiBold
                            }
                        }

                        MouseArea {
                            id: menuSizeMouse

                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                if (root.menuWidget)
                                    root.setWidgetSize(root.menuWidget.id, menuSizeRow.modelData);
                                root.closeContextMenu();
                            }
                        }
                    }
                }

                Rectangle {
                    width: parent.width - 12
                    anchors.horizontalCenter: parent.horizontalCenter
                    height: 1
                    color: Quiet.line
                }

                Rectangle {
                    visible: root.menuWidgetKey.length > 0
                    width: parent.width
                    height: 30
                    radius: 6
                    color: dockPinMenuMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: WidgetHub.isInDock(root.menuWidgetKey)
                            ? Tr.tr("Remove from Dock")
                            : Tr.tr("Pin to Dock")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: dockPinMenuMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            const k = root.menuWidgetKey;
                            root.closeContextMenu();
                            if (k)
                                WidgetHub.toggleInDock(k);
                        }
                    }
                }

                Rectangle {
                    width: parent.width
                    height: 30
                    radius: 6
                    color: removeMenuMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: Tr.tr("Remove Widget")
                        color: "#e5484d"
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: removeMenuMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            const id = root.menuWidgetId;
                            root.closeContextMenu();
                            if (id)
                                root.removeWidget(id);
                        }
                    }
                }
            }
        }
    }

    Item {
        id: gallery

        visible: root.galleryVisible
        z: 20
        width: Math.max(360, Math.min(796, root.width - 48))
        height: Math.max(320, Math.min(540, root.height - 96))
        anchors.centerIn: parent

        RectangularShadow {
            anchors.fill: galleryFrame
            radius: galleryFrame.radius
            blur: 40
            spread: -6
            offset.y: 14
            color: Quiet.light ? Qt.alpha("#0a1630", 0.22) : Qt.rgba(0, 0, 0, 0.58)
        }

        Rectangle {
            id: galleryFrame

            anchors.fill: parent
            radius: 22
            color: Quiet.panel
            border.width: 1
            border.color: Quiet.floatingLine
            clip: true

            MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                onWheel: wheel => wheel.accepted = true
            }

            RowLayout {
                anchors.fill: parent
                spacing: 0

                Item {
                    Layout.preferredWidth: 224
                    Layout.fillHeight: true

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 14
                        spacing: 10

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: 32
                            radius: 9
                            color: Quiet.field
                            border.width: searchInput.activeFocus ? 1.5 : 1
                            border.color: searchInput.activeFocus ? Quiet.accent : Quiet.line

                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 10
                                anchors.rightMargin: 8
                                spacing: 6

                                Canvas {
                                    Layout.preferredWidth: 13
                                    Layout.preferredHeight: 13
                                    onPaint: {
                                        const ctx = getContext("2d");
                                        ctx.reset();
                                        ctx.strokeStyle = `${Quiet.dim}`;
                                        ctx.lineWidth = 1.6;
                                        ctx.lineCap = "round";
                                        ctx.beginPath();
                                        ctx.arc(5.5, 5.5, 4.2, 0, Math.PI * 2);
                                        ctx.moveTo(8.8, 8.8);
                                        ctx.lineTo(12.0, 12.0);
                                        ctx.stroke();
                                    }
                                }

                                Item {
                                    Layout.fillWidth: true
                                    Layout.fillHeight: true

                                    Text {
                                        anchors.fill: parent
                                        verticalAlignment: Text.AlignVCenter
                                        visible: searchInput.text.length === 0
                                        text: Tr.tr("Search Widgets")
                                        color: Quiet.dim
                                        font.pixelSize: 12
                                        elide: Text.ElideRight
                                        textFormat: Text.PlainText
                                    }

                                    TextInput {
                                        id: searchInput

                                        anchors.fill: parent
                                        verticalAlignment: TextInput.AlignVCenter
                                        color: Quiet.ink
                                        selectionColor: Quiet.accent
                                        selectedTextColor: "#ffffff"
                                        font.pixelSize: 12
                                        clip: true
                                        onTextChanged: root.searchQuery = text
                                    }
                                }

                                Rectangle {
                                    visible: searchInput.text.length > 0
                                    Layout.preferredWidth: 16
                                    Layout.preferredHeight: 16
                                    radius: 8
                                    color: Quiet.selected

                                    Text {
                                        anchors.centerIn: parent
                                        text: "×"
                                        color: Quiet.dim
                                        font.pixelSize: 12
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: {
                                            searchInput.text = "";
                                            root.searchQuery = "";
                                        }
                                    }
                                }
                            }
                        }

                        ListView {
                            id: sidebarList

                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            spacing: 2
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds
                            model: root.sidebarEntries
                            ScrollBar.vertical: ScrollBar {
                                policy: ScrollBar.AsNeeded
                                width: 5
                            }

                            delegate: Rectangle {
                                id: sidebarRow

                                required property var modelData
                                readonly property bool selected: root.effectiveSource === modelData.id

                                width: ListView.view.width
                                height: 34
                                radius: 8
                                color: selected ? Quiet.accent : (rowMouse.containsMouse ? Quiet.selected : "transparent")

                                RowLayout {
                                    anchors.fill: parent
                                    anchors.leftMargin: 8
                                    anchors.rightMargin: 10
                                    spacing: 9

                                    Item {
                                        Layout.preferredWidth: 20
                                        Layout.preferredHeight: 20

                                        Grid {
                                            visible: sidebarRow.modelData.isAll
                                            anchors.centerIn: parent
                                            rows: 2
                                            columns: 2
                                            spacing: 2

                                            Repeater {
                                                model: 4

                                                delegate: Rectangle {
                                                    width: 7
                                                    height: 7
                                                    radius: 2
                                                    color: sidebarRow.selected ? "#ffffff" : Quiet.dim
                                                }
                                            }
                                        }

                                        Image {
                                            visible: !sidebarRow.modelData.isAll
                                            anchors.fill: parent
                                            source: sidebarRow.modelData.iconSource
                                            sourceSize: Qt.size(40, 40)
                                            fillMode: Image.PreserveAspectFit
                                            smooth: true
                                            mipmap: true
                                        }
                                    }

                                    Text {
                                        Layout.fillWidth: true
                                        text: sidebarRow.modelData.name
                                        color: sidebarRow.selected ? "#ffffff" : Quiet.ink
                                        font.pixelSize: 13
                                        font.weight: sidebarRow.selected ? Font.DemiBold : Font.Normal
                                        elide: Text.ElideRight
                                        textFormat: Text.PlainText
                                    }
                                }

                                MouseArea {
                                    id: rowMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        root.selectedSource = sidebarRow.modelData.id;
                                        previewFlick.contentY = 0;
                                    }
                                }
                            }
                        }
                    }
                }

                Rectangle {
                    Layout.preferredWidth: 1
                    Layout.fillHeight: true
                    color: Quiet.line
                }

                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true

                    Flickable {
                        id: previewFlick

                        anchors.fill: parent
                        contentWidth: width
                        contentHeight: previewContainer.implicitHeight + 48
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar {
                            policy: ScrollBar.AsNeeded
                            width: 6
                        }

                        Item {
                            id: previewContainer

                            width: previewFlick.width
                            implicitHeight: Math.max(emptyLabel.visible ? 180 : 0, previewGrid.implicitHeight) + 8

                            Text {
                                id: emptyLabel

                                visible: root.previewItems.length === 0
                                anchors.centerIn: parent
                                text: WidgetHub.catalogError || Tr.tr("No matching widgets")
                                color: Quiet.dim
                                font.pixelSize: 13
                                textFormat: Text.PlainText
                            }

                            Flow {
                                id: previewGrid

                                x: 28
                                y: 24
                                width: Math.max(220, parent.width - 56)
                                spacing: 20

                                Repeater {
                                    model: root.previewItems

                                    delegate: Column {
                                        id: previewTile

                                        required property var modelData
                                        readonly property string wkey: modelData.key
                                        readonly property string chosenSize: root.selectedPreviewSize(modelData)
                                        readonly property bool isSmall: chosenSize === "small"
                                        readonly property bool inDock: WidgetHub.isInDock(wkey)
                                        readonly property bool onDesktop: WidgetHub.isOnDesktop(wkey, root.screenName)
                                        readonly property real cardW: isSmall ? 228 : Math.min(472, previewGrid.width)
                                        readonly property real cardH: chosenSize === "large" ? 272 : (chosenSize === "medium" ? 190 : 162)
                                        readonly property var liveSnap: WidgetHub.snapshots[wkey] ?? null
                                        readonly property var sampleSnap: WidgetHub.sampleSnapshot(wkey)
                                        readonly property var effectiveSnap: liveSnap ?? sampleSnap
                                        readonly property string previewHeadline: WidgetHub.headlineFor(
                                            modelData.label,
                                            effectiveSnap,
                                            modelData.appName
                                        )
                                        readonly property string previewSubline: WidgetHub.sublineFor(
                                            modelData.label,
                                            effectiveSnap
                                        )
                                        readonly property var sourceItems: (liveSnap?.items?.length ?? 0) > 0
                                            ? liveSnap.items
                                            : (liveSnap ? [] : (sampleSnap.items ?? []))
                                        readonly property var previewRows: sourceItems.slice(
                                            0,
                                            chosenSize === "large" ? 6 : (chosenSize === "medium" ? 4 : 3)
                                        )

                                        function triggerAdd(): void {
                                            root.addUnifiedWidget(wkey, chosenSize);
                                            root.galleryVisible = false;
                                            root.editing = true;
                                        }

                                        width: cardW
                                        spacing: 8

                                        Item {
                                            width: previewTile.cardW
                                            height: previewTile.cardH

                                            RectangularShadow {
                                                anchors.fill: previewCard
                                                radius: previewCard.radius
                                                blur: 18
                                                spread: -4
                                                offset.y: 5
                                                color: Quiet.light ? Qt.alpha("#0a1630", 0.1) : Qt.rgba(0, 0, 0, 0.35)
                                            }

                                            Rectangle {
                                                id: previewCard

                                                anchors.fill: parent
                                                radius: 18
                                                color: root.previewCardBg
                                                border.width: 1
                                                border.color: cardMouse.containsMouse ? Quiet.accent : Quiet.floatingLine
                                                clip: true
                                                scale: cardMouse.containsMouse ? 1.012 : 1.0

                                                Behavior on scale {
                                                    NumberAnimation {
                                                        duration: 120
                                                        easing.type: Easing.OutCubic
                                                    }
                                                }

                                                // Live sparkline preview in Gallery for CPU / Network
                                                Canvas {
                                                    visible: previewTile.wkey === "cpu_sparkline" || previewTile.wkey === "net_sparkline"
                                                    readonly property int rev: WidgetHub.statsTickRev
                                                    anchors.left: parent.left
                                                    anchors.right: parent.right
                                                    anchors.bottom: parent.bottom
                                                    height: Math.round(parent.height * 0.48)
                                                    onRevChanged: requestPaint()
                                                    onWidthChanged: requestPaint()
                                                    onPaint: {
                                                        const ctx = getContext("2d");
                                                        ctx.clearRect(0, 0, width, height);
                                                        if (previewTile.wkey === "cpu_sparkline") {
                                                            WidgetHub.paintSmoothArea(
                                                                ctx, width, height, WidgetHub.cpuHistory, 1.0,
                                                                Quiet.light ? "#059669" : "#34d399",
                                                                Quiet.light ? "5, 150, 105" : "52, 211, 153",
                                                                0.25
                                                            );
                                                        } else {
                                                            let peak = 32768;
                                                            for (let i = 0; i < WidgetHub.rxHistory.length; ++i)
                                                                peak = Math.max(peak, WidgetHub.rxHistory[i] || 0, WidgetHub.txHistory[i] || 0);
                                                            WidgetHub.paintSmoothArea(
                                                                ctx, width, height, WidgetHub.rxHistory, peak,
                                                                Quiet.light ? "#0284c7" : "#38bdf8",
                                                                Quiet.light ? "2, 132, 199" : "56, 189, 248",
                                                                0.25
                                                            );
                                                        }
                                                    }
                                                }

                                                ColumnLayout {
                                                    anchors.fill: parent
                                                    anchors.margins: 15
                                                    spacing: 4

                                                    RowLayout {
                                                        Layout.fillWidth: true
                                                        spacing: 6

                                                        Image {
                                                            visible: !previewTile.modelData.isSystem && !!previewTile.modelData.iconSource
                                                            Layout.preferredWidth: 14
                                                            Layout.preferredHeight: 14
                                                            source: previewTile.modelData.iconSource ?? ""
                                                            sourceSize: Qt.size(28, 28)
                                                            fillMode: Image.PreserveAspectFit
                                                            smooth: true
                                                        }

                                                        Shape {
                                                            visible: Boolean(previewTile.modelData.isSystem && previewTile.modelData.iconSvg)
                                                            Layout.preferredWidth: 14
                                                            Layout.preferredHeight: 14
                                                            preferredRendererType: Shape.CurveRenderer
                                                            ShapePath {
                                                                fillColor: "transparent"
                                                                strokeColor: Quiet.dim
                                                                strokeWidth: 1.4
                                                                capStyle: ShapePath.RoundCap
                                                                joinStyle: ShapePath.RoundJoin
                                                                PathSvg { path: previewTile.modelData.iconSvg ?? "" }
                                                            }
                                                        }

                                                        Text {
                                                            Layout.fillWidth: true
                                                            text: previewTile.wkey === "weather"
                                                                ? (Weather.city || Quiet.dockWeatherLocation || previewTile.modelData.label)
                                                                : previewTile.modelData.label
                                                            color: Quiet.dim
                                                            font.pixelSize: 12
                                                            font.weight: Font.Medium
                                                            elide: Text.ElideRight
                                                            textFormat: Text.PlainText
                                                        }
                                                    }

                                                    Text {
                                                        Layout.fillWidth: true
                                                        visible: previewTile.wkey !== "dot_progress" && previewTile.wkey !== "quick_actions"
                                                        text: previewTile.wkey === "clock"
                                                            ? `${Time.hourStr}:${Time.minuteStr}`
                                                            : previewTile.wkey === "weather"
                                                                ? WidgetHub.currentTempText(true)
                                                                : previewTile.wkey === "cpu_sparkline"
                                                                    ? `${Math.round(Cpu.percentage * 100)}% CPU · ${Math.round(Memory.percentage * 100)}% RAM`
                                                                    : previewTile.wkey === "net_sparkline"
                                                                        ? `↓ ${WidgetHub.formatRate(NetworkUsage.downloadSpeed)}/s   ↑ ${WidgetHub.formatRate(NetworkUsage.uploadSpeed)}/s`
                                                                        : previewTile.wkey === "pomodoro"
                                                                            ? WidgetHub.formatPomo(WidgetHub.pomoRemaining)
                                                                            : previewTile.wkey === "now_playing"
                                                                                ? (Players.active?.trackTitle || Tr.tr("Nothing playing"))
                                                                                : previewTile.previewHeadline
                                                        color: Quiet.ink
                                                        font.pixelSize: (previewTile.wkey === "clock" || previewTile.wkey === "weather" || previewTile.wkey === "pomodoro") ? 28 : 17
                                                        font.weight: Font.DemiBold
                                                        elide: Text.ElideRight
                                                        textFormat: Text.PlainText
                                                    }

                                                    Text {
                                                        Layout.fillWidth: true
                                                        visible: previewTile.wkey === "clock"
                                                            || previewTile.wkey === "weather"
                                                            || previewTile.wkey === "now_playing"
                                                            || (!previewTile.modelData.isSystem && previewTile.previewSubline.length > 0)
                                                        text: previewTile.wkey === "clock"
                                                            ? Time.format("dddd, MMMM d")
                                                            : previewTile.wkey === "weather"
                                                                ? Weather.description
                                                                : previewTile.wkey === "now_playing"
                                                                    ? (Players.active?.trackArtist || Tr.tr("Media playback"))
                                                                    : previewTile.previewSubline
                                                        color: Quiet.dim
                                                        font.pixelSize: 12
                                                        elide: Text.ElideRight
                                                        textFormat: Text.PlainText
                                                    }

                                                    // Dot Progress Gallery Preview
                                                    Column {
                                                        id: galDotPrev
                                                        visible: previewTile.wkey === "dot_progress"
                                                        spacing: 8
                                                        readonly property var pstat: WidgetHub.progressStats()

                                                        Grid {
                                                            columns: 12
                                                            rows: 2
                                                            columnSpacing: 6
                                                            rowSpacing: 6
                                                            Repeater {
                                                                model: 24
                                                                delegate: Rectangle {
                                                                    required property int index
                                                                    width: 6.4
                                                                    height: 6.4
                                                                    radius: 3.2
                                                                    color: Quiet.ink
                                                                    opacity: index < (galDotPrev.pstat?.litDots ?? 0) ? 0.90 : 0.20
                                                                }
                                                            }
                                                        }

                                                        Text {
                                                            text: `${galDotPrev.pstat?.label ?? ""} · ${galDotPrev.pstat?.percent ?? 0}%`
                                                            color: Quiet.ink
                                                            font.pixelSize: 16
                                                            font.weight: Font.Bold
                                                        }
                                                    }

                                                    // Quick Actions Gallery Preview
                                                    RowLayout {
                                                        visible: previewTile.wkey === "quick_actions"
                                                        Layout.fillWidth: true
                                                        Layout.topMargin: 8
                                                        spacing: 8

                                                        Repeater {
                                                            model: [Tr.tr("Capture"), Tr.tr("Lock")]
                                                            delegate: Rectangle {
                                                                required property string modelData
                                                                Layout.fillWidth: true
                                                                implicitHeight: 54
                                                                radius: 10
                                                                color: Quiet.selected
                                                                Text {
                                                                    anchors.centerIn: parent
                                                                    text: modelData
                                                                    color: Quiet.ink
                                                                    font.pixelSize: 12
                                                                    font.weight: Font.Medium
                                                                }
                                                            }
                                                        }
                                                    }

                                                    Repeater {
                                                        model: !previewTile.modelData.isSystem ? previewTile.previewRows : []

                                                        delegate: RowLayout {
                                                            id: snapRow

                                                            required property var modelData

                                                            Layout.fillWidth: true
                                                            spacing: 8

                                                            Text {
                                                                Layout.fillWidth: true
                                                                text: snapRow.modelData.title ?? ""
                                                                color: Quiet.ink
                                                                font.pixelSize: 12
                                                                elide: Text.ElideRight
                                                                textFormat: Text.PlainText
                                                            }

                                                            Text {
                                                                visible: !!snapRow.modelData.detail
                                                                Layout.maximumWidth: parent.width * 0.52
                                                                text: snapRow.modelData.detail ?? ""
                                                                color: Quiet.dim
                                                                font.pixelSize: 11
                                                                elide: Text.ElideRight
                                                                horizontalAlignment: Text.AlignRight
                                                                textFormat: Text.PlainText
                                                            }
                                                        }
                                                    }

                                                    Item {
                                                        Layout.fillHeight: true
                                                    }

                                                    RowLayout {
                                                        visible: previewTile.wkey === "now_playing"
                                                        Layout.fillWidth: true
                                                        spacing: 6

                                                        Repeater {
                                                            model: [Tr.tr("Previous"), Tr.tr("Play"), Tr.tr("Next")]

                                                            delegate: Rectangle {
                                                                id: mediaBtn

                                                                required property string modelData

                                                                Layout.fillWidth: true
                                                                implicitHeight: 24
                                                                radius: 7
                                                                color: Quiet.selected

                                                                Text {
                                                                    anchors.centerIn: parent
                                                                    text: mediaBtn.modelData
                                                                    color: Quiet.ink
                                                                    font.pixelSize: 10
                                                                    textFormat: Text.PlainText
                                                                }
                                                            }
                                                        }
                                                    }

                                                    RowLayout {
                                                        visible: !previewTile.modelData.isSystem
                                                            && (previewTile.modelData.actions?.length ?? 0) > 0
                                                        Layout.fillWidth: true
                                                        spacing: 6

                                                        Repeater {
                                                            model: (previewTile.modelData.actions ?? []).slice(0, 2)

                                                            delegate: Rectangle {
                                                                id: actionChip

                                                                required property var modelData

                                                                Layout.fillWidth: true
                                                                implicitHeight: 24
                                                                radius: 7
                                                                color: Quiet.selected

                                                                Text {
                                                                    anchors.fill: parent
                                                                    anchors.leftMargin: 6
                                                                    anchors.rightMargin: 6
                                                                    text: root.localizedText(actionChip.modelData.label, actionChip.modelData.id)
                                                                    color: Quiet.ink
                                                                    font.pixelSize: 10
                                                                    elide: Text.ElideRight
                                                                    horizontalAlignment: Text.AlignHCenter
                                                                    verticalAlignment: Text.AlignVCenter
                                                                    textFormat: Text.PlainText
                                                                }
                                                            }
                                                        }
                                                    }
                                                }

                                                MouseArea {
                                                    id: cardMouse

                                                    anchors.fill: parent
                                                    hoverEnabled: true
                                                    cursorShape: Qt.PointingHandCursor
                                                    onClicked: previewTile.triggerAdd()
                                                }
                                            }

                                            Rectangle {
                                                visible: cardMouse.containsMouse || plusMouse.containsMouse
                                                x: -7
                                                y: -7
                                                width: 26
                                                height: 26
                                                radius: 13
                                                color: "#28c840"
                                                border.width: 2
                                                border.color: Quiet.panel

                                                Text {
                                                    anchors.centerIn: parent
                                                    anchors.verticalCenterOffset: -1
                                                    text: "+"
                                                    color: "#ffffff"
                                                    font.pixelSize: 17
                                                    font.weight: Font.Bold
                                                }

                                                MouseArea {
                                                    id: plusMouse

                                                    anchors.fill: parent
                                                    hoverEnabled: true
                                                    cursorShape: Qt.PointingHandCursor
                                                    onClicked: previewTile.triggerAdd()
                                                }
                                            }
                                        }

                                        Text {
                                            width: parent.width
                                            horizontalAlignment: Text.AlignHCenter
                                            text: previewTile.modelData.label
                                            color: Quiet.ink
                                            font.pixelSize: 12
                                            font.weight: Font.Medium
                                            elide: Text.ElideRight
                                            textFormat: Text.PlainText
                                        }

                                        // Unified Size + Surface Placement Bar (Desktop & Dock)
                                        Row {
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            spacing: 5

                                            Repeater {
                                                model: (previewTile.modelData.sizes?.length ?? 0) > 1 ? previewTile.modelData.sizes : []

                                                delegate: Rectangle {
                                                    id: sizePill

                                                    required property string modelData
                                                    readonly property bool active: previewTile.chosenSize === modelData

                                                    width: 22
                                                    height: 22
                                                    radius: 11
                                                    color: active ? Quiet.ink : Quiet.field
                                                    border.width: active ? 0 : 1
                                                    border.color: Quiet.line

                                                    Text {
                                                        anchors.centerIn: parent
                                                        text: sizePill.modelData === "large" ? "L" : (sizePill.modelData === "medium" ? "M" : "S")
                                                        color: sizePill.active ? (Quiet.light ? "#ffffff" : "#11141c") : Quiet.dim
                                                        font.pixelSize: 10
                                                        font.weight: Font.DemiBold
                                                        textFormat: Text.PlainText
                                                    }

                                                    MouseArea {
                                                        anchors.fill: parent
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: root.setPreviewSize(previewTile.modelData.key, sizePill.modelData)
                                                    }
                                                }
                                            }

                                            Rectangle {
                                                width: deskPillText.implicitWidth + 14
                                                height: 22
                                                radius: 11
                                                color: previewTile.onDesktop ? Qt.alpha(Quiet.accent, 0.16) : Quiet.field
                                                border.width: 1
                                                border.color: previewTile.onDesktop ? Qt.alpha(Quiet.accent, 0.45) : Quiet.line

                                                Text {
                                                    id: deskPillText
                                                    anchors.centerIn: parent
                                                    text: previewTile.onDesktop ? Tr.tr("✓ Desktop") : Tr.tr("+ Desktop")
                                                    color: previewTile.onDesktop ? Quiet.accent : Quiet.ink
                                                    font.pixelSize: 10
                                                    font.weight: Font.DemiBold
                                                    textFormat: Text.PlainText
                                                }

                                                MouseArea {
                                                    anchors.fill: parent
                                                    cursorShape: Qt.PointingHandCursor
                                                    onClicked: WidgetHub.toggleOnDesktop(previewTile.wkey, previewTile.chosenSize, root.screenName)
                                                }
                                            }

                                            Rectangle {
                                                width: dockPillText.implicitWidth + 14
                                                height: 22
                                                radius: 11
                                                color: previewTile.inDock ? Qt.alpha(Quiet.accent, 0.16) : Quiet.field
                                                border.width: 1
                                                border.color: previewTile.inDock ? Qt.alpha(Quiet.accent, 0.45) : Quiet.line

                                                Text {
                                                    id: dockPillText
                                                    anchors.centerIn: parent
                                                    text: previewTile.inDock ? Tr.tr("✓ Dock") : Tr.tr("+ Dock")
                                                    color: previewTile.inDock ? Quiet.accent : Quiet.ink
                                                    font.pixelSize: 10
                                                    font.weight: Font.DemiBold
                                                    textFormat: Text.PlainText
                                                }

                                                MouseArea {
                                                    anchors.fill: parent
                                                    cursorShape: Qt.PointingHandCursor
                                                    onClicked: WidgetHub.toggleInDock(previewTile.wkey)
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Rectangle {
                        anchors.top: parent.top
                        anchors.right: parent.right
                        anchors.margins: 12
                        width: 26
                        height: 26
                        radius: 13
                        color: closeMouse.containsMouse ? Quiet.selected : Quiet.field
                        border.width: 1
                        border.color: Quiet.line

                        Text {
                            anchors.centerIn: parent
                            anchors.verticalCenterOffset: -1
                            text: "×"
                            color: Quiet.dim
                            font.pixelSize: 16
                        }

                        MouseArea {
                            id: closeMouse

                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.galleryVisible = false
                        }
                    }
                }
            }
        }
    }
}
