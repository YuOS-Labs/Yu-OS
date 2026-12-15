pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Controls.Basic
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n
import Caelestia.State
import qs.services

Item {
    id: root

    required property var screen
    property bool editing: false
    property bool galleryVisible: false
    property var appCatalog: null
    property string catalogError: ""
    property string selectedSource: "__all__"
    property string searchQuery: ""
    property var previewSizes: ({})
    property var previewSnapshots: ({})
    property var previewQueue: []
    property var activePreviewTarget: null
    property int activeDragCount: 0
    property string menuWidgetId: ""
    property real menuX: 0
    property real menuY: 0

    readonly property bool dragging: activeDragCount > 0
    readonly property var menuWidget: widgets.find(w => w.id === menuWidgetId) ?? null
    readonly property bool menuOpen: menuWidgetId.length > 0 && menuWidget !== null
    readonly property var menuWidgetSizes: menuWidget?.kind === "app"
        ? (widgetInfo(menuWidget.appId, menuWidget.widgetId)?.sizes ?? ["small"])
        : ["small"]
    readonly property bool zhLocale: Qt.locale().name.startsWith("zh")
    readonly property string screenName: screen?.name ?? ""
    readonly property real widgetWidth: Math.max(1, Math.min(236, width - 24))
    readonly property color previewCardBg: Quiet.light ? "#ffffff" : "#1b202d"
    readonly property var savedWidgets: {
        const values = Quiet.widgetLayouts[screenName];
        return Array.isArray(values) ? values : [];
    }
    readonly property var widgets: savedWidgets.filter(widget =>
        widget
        && typeof widget.id === "string"
        && (widget.kind === "clock" || widget.kind === "media"
            || (widget.kind === "app" && typeof widget.appId === "string"
                && typeof widget.widgetId === "string"))
    ).slice(0, 12)
    readonly property var appWidgetItems: {
        const items = [];
        for (const app of (appCatalog?.apps ?? [])) {
            const appName = root.localizedText(app.name, app.id);
            for (const widget of (app.widgets ?? [])) {
                items.push({
                    key: `${app.id}:${widget.id}`,
                    kind: "app",
                    appId: app.id,
                    appName: appName,
                    widgetId: widget.id,
                    label: root.localizedText(widget.label, widget.id),
                    sizes: widget.sizes?.length ? widget.sizes : ["small"],
                    size: widget.sizes?.[0] ?? "small",
                    desktopId: widget.desktop_id ?? "",
                    iconSource: widget.desktop_id ? Quiet.icon(widget.desktop_id) : Quiet.appIcon(app.id, appName),
                    actions: widget.actions ?? []
                });
            }
        }
        return items;
    }
    readonly property var gallerySources: {
        const sources = [
            {
                id: "clock",
                name: Tr.tr("Clock"),
                iconSource: Quickshell.iconPath("preferences-system-time", true) || Quiet.icon("com.yuos.Settings"),
                widgets: [{
                    key: "clock",
                    kind: "clock",
                    appId: "clock",
                    appName: Tr.tr("Clock"),
                    widgetId: "clock",
                    label: Tr.tr("Clock"),
                    sizes: ["small"],
                    desktopId: "",
                    actions: []
                }]
            },
            {
                id: "media",
                name: Tr.tr("Now Playing"),
                iconSource: Quickshell.iconPath("multimedia-audio-player", true) || Quickshell.iconPath("audio-x-generic", true),
                widgets: [{
                    key: "media",
                    kind: "media",
                    appId: "media",
                    appName: Tr.tr("Now Playing"),
                    widgetId: "media",
                    label: Tr.tr("Now Playing"),
                    sizes: ["small"],
                    desktopId: "",
                    actions: []
                }]
            }
        ];
        for (const app of (appCatalog?.apps ?? [])) {
            const rawWidgets = app.widgets ?? [];
            if (rawWidgets.length === 0)
                continue;
            const appName = root.localizedText(app.name, app.id);
            const firstDesktop = rawWidgets[0]?.desktop_id ?? "";
            sources.push({
                id: app.id,
                name: appName,
                iconSource: firstDesktop ? Quiet.icon(firstDesktop) : Quiet.appIcon(app.id, appName),
                widgets: rawWidgets.map(widget => ({
                    key: `${app.id}:${widget.id}`,
                    kind: "app",
                    appId: app.id,
                    appName: appName,
                    widgetId: widget.id,
                    label: root.localizedText(widget.label, widget.id),
                    sizes: widget.sizes?.length ? widget.sizes : ["small"],
                    desktopId: widget.desktop_id ?? "",
                    iconSource: widget.desktop_id ? Quiet.icon(widget.desktop_id) : Quiet.appIcon(app.id, appName),
                    actions: widget.actions ?? []
                }))
            });
        }
        return sources;
    }
    readonly property var filteredSources: {
        const q = searchQuery.trim().toLowerCase();
        if (!q)
            return gallerySources;
        const matched = [];
        for (const src of gallerySources) {
            const nameHit = src.name.toLowerCase().includes(q) || src.id.toLowerCase().includes(q);
            const widgets = nameHit
                ? src.widgets
                : src.widgets.filter(w => w.label.toLowerCase().includes(q) || w.widgetId.toLowerCase().includes(q));
            if (widgets.length > 0) {
                matched.push({
                    id: src.id,
                    name: src.name,
                    iconSource: src.iconSource,
                    widgets: widgets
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
        if (!map || typeof map !== "object")
            return fallback;
        if (zhLocale && typeof map["zh-CN"] === "string" && map["zh-CN"].length > 0)
            return map["zh-CN"];
        if (typeof map.en === "string" && map.en.length > 0)
            return map.en;
        return fallback;
    }

    function openContextMenu(widgetId: string, px: real, py: real): void {
        menuWidgetId = widgetId;
        menuX = Math.max(12, Math.min(width - 208, px));
        menuY = Math.max(12, Math.min(height - 230, py));
    }

    function closeContextMenu(): void {
        menuWidgetId = "";
    }

    function setWidgetSize(id: string, size: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.map(item =>
            item?.id === id ? Object.assign({}, item, { size }) : item
        ));
    }

    function sampleSnapshot(item: var): var {
        const samples = {
            "yuos-settings:sound": {
                title: "Sound",
                detail: "75%",
                items: [
                    { title: "Speakers", detail: "Output · 75%" },
                    { title: "Microphone", detail: "Input · 60%" }
                ]
            },
            "yuos-settings:devices": {
                title: "Bluetooth",
                detail: "On",
                items: [
                    { title: "Wireless Headphones", detail: "Connected" },
                    { title: "Magic Trackpad", detail: "Connected" }
                ]
            },
            "calendar:today": {
                title: "Today's agenda",
                detail: "2 events today",
                items: [
                    { title: "Design review", detail: "10:00 – 11:00" },
                    { title: "Product sync", detail: "14:30 – 15:15" },
                    { title: "Release check-in", detail: "17:00 – 17:30" }
                ]
            },
            "calendar:tasks": {
                title: "Today's tasks",
                detail: "3 open tasks",
                items: [
                    { title: "Finalize desktop polish", detail: "Today" },
                    { title: "Review PR notes", detail: "15:00" },
                    { title: "Publish build", detail: "18:00" }
                ]
            },
            "yuos-mail:unread": {
                title: "Unread mail",
                detail: "2 unread",
                items: [
                    { title: "Weekly engineering digest", detail: "team@yuos.dev" },
                    { title: "Build pipeline succeeded", detail: "ci@yuos.dev" }
                ]
            },
            "yuos-files:recent": {
                title: "Recent files",
                detail: "Recently modified",
                items: [
                    { title: "Notes.md", detail: "Today · Documents" },
                    { title: "Architecture.pdf", detail: "Yesterday · Downloads" },
                    { title: "Wallpaper.png", detail: "Pictures" },
                    { title: "Report.xlsx", detail: "Documents" }
                ]
            },
            "hardware-center:status": {
                title: "System status",
                detail: "Memory 42% · Disk 57%",
                items: [
                    { title: "CPU load", detail: "0.84 / 0.71 / 0.62" },
                    { title: "Memory", detail: "13.4 / 32.0 GiB" },
                    { title: "Disk /", detail: "103 / 192 GiB" },
                    { title: "Temperature", detail: "48 °C" }
                ]
            },
            "yuos-settings:status": {
                title: "Network",
                detail: "Connected · Wi-Fi",
                items: [
                    { title: "Wi-Fi", detail: "wlan0 · 94%" }
                ]
            },
            "yuos-settings:battery": {
                title: "Battery",
                detail: "98%",
                items: [
                    { title: "BAT0 98%", detail: "Charging" }
                ]
            },
            "storage-manager:volumes": {
                title: "Storage",
                detail: "1 mounted volume",
                items: [
                    { title: "/", detail: "80 GiB free of 192 GiB" }
                ]
            },
            "workspace:recent": {
                title: "Recent workspace items",
                detail: "2 active items",
                items: [
                    { title: "Desktop widgets spec", detail: "Yu OS · note" },
                    { title: "Release checklist", detail: "Yu OS · doc" }
                ]
            }
        };
        return samples[item.key] ?? {
            title: item.label,
            detail: item.appName,
            items: []
        };
    }

    function headlineFor(label: string, snap: var, fallback: string): string {
        const rawTitle = (snap?.title ?? "").trim();
        const rawDetail = (snap?.detail ?? "").trim();
        if (rawTitle.length > 0 && rawTitle.toLowerCase() !== label.trim().toLowerCase())
            return rawTitle;
        if (rawDetail.length > 0)
            return rawDetail;
        return rawTitle || fallback;
    }

    function sublineFor(label: string, snap: var): string {
        const rawTitle = (snap?.title ?? "").trim();
        const rawDetail = (snap?.detail ?? "").trim();
        if (rawTitle.length > 0 && rawTitle.toLowerCase() !== label.trim().toLowerCase())
            return rawDetail;
        return "";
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
        const pending = [...previewQueue];
        for (const item of previewItems) {
            if (item.kind !== "app")
                continue;
            if (previewSnapshots[item.key])
                continue;
            if (activePreviewTarget?.key === item.key)
                continue;
            if (!pending.some(entry => entry.key === item.key))
                pending.push({ key: item.key, appId: item.appId, widgetId: item.widgetId });
        }
        previewQueue = pending;
        pumpPreviewQueue();
    }

    function pumpPreviewQueue(): void {
        if (previewRead.running || previewQueue.length === 0)
            return;
        const next = previewQueue[0];
        previewQueue = previewQueue.slice(1);
        activePreviewTarget = next;
        previewRead.command = [
            "/usr/bin/python3",
            Quickshell.shellPath("utils/scripts/desktop_control.py"),
            "widget-call",
            "--app-id", next.appId,
            "--widget-id", next.widgetId
        ];
        previewRead.stdinEnabled = true;
        previewRead.running = true;
    }

    function cardRect(widget: var): var {
        const size = widget?.kind === "app" ? (widget.size ?? "small") : "small";
        const cardWidth = size === "small" ? widgetWidth : Math.min(484, width - 24);
        const cardHeight = widget?.kind === "clock" ? 132
            : widget?.kind !== "app" ? 152
                : size === "large" ? 340 : size === "medium" ? 244 : 204;
        return {
            x: Math.max(12, Math.min(width - cardWidth - 12, Number(widget?.x) || 24)),
            y: Math.max(72, Math.min(height - cardHeight - 12, Number(widget?.y) || 84)),
            width: cardWidth,
            height: cardHeight
        };
    }

    function widgetInfo(appId: string, widgetId: string): var {
        return appWidgetItems.find(widget => widget.appId === appId && widget.widgetId === widgetId) ?? null;
    }

    function addWidget(kind: string): void {
        if (kind !== "clock" && kind !== "media")
            return;
        if (savedWidgets.length >= 12) {
            Toaster.toast(Tr.tr("Widget limit reached"), Tr.tr("Remove a widget before adding another."), "error");
            return;
        }

        let sequence = Date.now();
        let id = `${kind}-${sequence.toString(36)}`;
        while (widgets.some(widget => widget.id === id)) {
            sequence++;
            id = `${kind}-${sequence.toString(36)}`;
        }

        const column = widgets.length % 3;
        const row = Math.floor(widgets.length / 3);
        const x = Math.max(12, Math.min(width - widgetWidth - 12, 24 + column * (widgetWidth + 12)));
        const y = Math.max(72, 84 + row * 172);
        Quiet.saveWidgetLayout(screenName, [...savedWidgets, { id, kind, x, y }]);
    }

    function addAppWidget(appId: string, widgetId: string, size: string): void {
        if (savedWidgets.length >= 12) {
            Toaster.toast(Tr.tr("Widget limit reached"), Tr.tr("Remove a widget before adding another."), "error");
            return;
        }

        let sequence = Date.now();
        let id = `app-${sequence.toString(36)}`;
        while (widgets.some(widget => widget.id === id)) {
            sequence++;
            id = `app-${sequence.toString(36)}`;
        }

        const itemWidth = size === "small" ? widgetWidth : Math.min(484, width - 24);
        const column = size === "small" ? widgets.length % 2 : 0;
        const row = Math.floor(widgets.length / 2);
        const x = Math.max(12, Math.min(width - itemWidth - 12, 24 + column * (itemWidth + 12)));
        const y = Math.max(72, 84 + row * 172);
        Quiet.saveWidgetLayout(screenName, [
            ...savedWidgets,
            { id, kind: "app", appId, widgetId, size, x, y }
        ]);
    }

    function removeWidget(id: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.filter(widget => widget?.id !== id));
    }

    function resizeWidget(id: string): void {
        const widget = savedWidgets.find(item => item?.id === id);
        if (widget?.kind !== "app")
            return;
        const sizes = widgetInfo(widget.appId, widget.widgetId)?.sizes ?? [];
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
    Component.onCompleted: catalogRead.running = true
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
        if (galleryVisible) {
            closeContextMenu();
            catalogError = "";
            if (!catalogRead.running)
                catalogRead.running = true;
            Qt.callLater(queuePreviewSnapshots);
        }
    }
    onPreviewItemsChanged: Qt.callLater(queuePreviewSnapshots)

    Process {
        id: catalogRead

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/desktop_control.py"), "widget-catalog"]
        stdout: StdioCollector {
            onStreamFinished: {
                let reply = null;
                try {
                    reply = JSON.parse(text);
                } catch (error) {
                    console.warn("Invalid desktop widget catalog response:", error);
                }
                if (reply?.ok && Array.isArray(reply?.result?.apps)) {
                    root.appCatalog = reply.result;
                    root.catalogError = "";
                    Qt.callLater(root.queuePreviewSnapshots);
                } else if (!root.appCatalog) {
                    root.catalogError = typeof reply?.error === "string"
                        ? reply.error : Tr.tr("Widgets could not be loaded.");
                }
            }
        }
    }

    Process {
        id: previewRead

        onStarted: {
            write("{\"arguments\":{}}\n");
            stdinEnabled = false;
        }
        stdout: StdioCollector {
            onStreamFinished: {
                const target = root.activePreviewTarget;
                root.activePreviewTarget = null;
                if (target) {
                    try {
                        const reply = JSON.parse(text);
                        if (reply?.ok && reply.result) {
                            const next = Object.assign({}, root.previewSnapshots);
                            next[target.key] = reply.result;
                            root.previewSnapshots = next;
                        }
                    } catch (error) {}
                }
                Qt.callLater(root.pumpPreviewQueue);
            }
        }
    }

    Repeater {
        model: root.widgets

        delegate: Item {
            id: widgetCard

            required property var modelData
            property var snapshot: null
            property var callAction: null
            property string openUri: ""
            property bool openHome: false
            property string snapshotError: ""
            property bool dragActive: false
            readonly property var appInfo: modelData.kind === "app"
                ? root.widgetInfo(modelData.appId, modelData.widgetId)
                : null
            readonly property string cardLabel: modelData.kind === "clock"
                ? Tr.tr("Clock")
                : modelData.kind === "media"
                    ? Tr.tr("Now Playing")
                    : (appInfo?.label ?? modelData.widgetId)
            readonly property string appHeadline: snapshot
                ? root.headlineFor(cardLabel, snapshot, appInfo?.appName ?? "")
                : (snapshotError ? Tr.tr("Unavailable") : Tr.tr("Loading..."))
            readonly property string appSubline: snapshot
                ? root.sublineFor(cardLabel, snapshot)
                : snapshotError
            readonly property var availableActions: (snapshot?.actions ?? []).filter(action =>
                appInfo?.actions?.some(declared => declared.id === action.id) ?? false
            )
            readonly property string size: modelData.kind === "app" ? (modelData.size ?? "small") : "small"
            readonly property var rect: root.cardRect(modelData)
            readonly property real savedX: rect.x
            readonly property real savedY: rect.y

            function refreshSnapshot(): void {
                if (modelData.kind !== "app" || appRefresh.running)
                    return;
                callAction = null;
                appRefresh.stdinEnabled = true;
                appRefresh.running = true;
            }

            function invokeAction(action: var): void {
                if (appRefresh.running)
                    return;
                openUri = "";
                openHome = false;
                callAction = action;
                appRefresh.stdinEnabled = true;
                appRefresh.running = true;
            }

            function openTarget(uri: string, home = false): void {
                if (appRefresh.running || !appInfo?.desktopId)
                    return;
                callAction = null;
                openUri = uri;
                openHome = home;
                appRefresh.stdinEnabled = true;
                appRefresh.running = true;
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

            Process {
                id: appRefresh

                command: [
                    "/usr/bin/python3",
                    Quickshell.shellPath("utils/scripts/desktop_control.py"),
                    "widget-call",
                    "--app-id", widgetCard.modelData.appId,
                    "--widget-id", widgetCard.modelData.widgetId
                ]
                onStarted: {
                    write(JSON.stringify(widgetCard.callAction
                        ? {
                            action_id: widgetCard.callAction.id,
                            arguments: widgetCard.callAction.arguments ?? {}
                        }
                        : widgetCard.openHome
                            ? { open_home: true, arguments: {} }
                            : widgetCard.openUri
                                ? { open_uri: widgetCard.openUri, arguments: {} }
                                : { arguments: {} }) + "\n");
                    stdinEnabled = false;
                }
                stdout: StdioCollector {
                    onStreamFinished: {
                        let reply = null;
                        try {
                            reply = JSON.parse(text);
                        } catch (error) {
                            console.warn("Invalid App widget response:", error);
                        }
                        if (reply?.ok
                                && widgetCard.callAction === null
                                && !widgetCard.openHome
                                && !widgetCard.openUri) {
                            widgetCard.snapshot = reply.result;
                            widgetCard.snapshotError = "";
                        } else if (reply?.ok
                                && (widgetCard.openHome || widgetCard.openUri)) {
                            widgetCard.snapshotError = "";
                        } else if (reply?.ok) {
                            widgetCard.snapshotError = "";
                            Qt.callLater(widgetCard.refreshSnapshot);
                        } else {
                            widgetCard.snapshotError = typeof reply?.error === "string"
                                ? reply.error : Tr.tr("Widget could not be refreshed.");
                        }
                        widgetCard.callAction = null;
                        widgetCard.openUri = "";
                        widgetCard.openHome = false;
                    }
                }
            }

            Timer {
                id: snapshotTimer

                running: widgetCard.modelData.kind === "app"
                repeat: true
                interval: Math.max(30, Number(widgetCard.snapshot?.refresh_seconds) || 300) * 1000
                triggeredOnStart: true
                onTriggered: widgetCard.refreshSnapshot()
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
                    spacing: 4

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 6

                        Image {
                            visible: widgetCard.modelData.kind === "app" && !!(widgetCard.appInfo?.iconSource)
                            Layout.preferredWidth: 14
                            Layout.preferredHeight: 14
                            source: widgetCard.appInfo?.iconSource ?? ""
                            sourceSize: Qt.size(28, 28)
                            fillMode: Image.PreserveAspectFit
                            smooth: true
                        }

                        Text {
                            Layout.fillWidth: true
                            text: widgetCard.cardLabel
                            color: Quiet.dim
                            font.pixelSize: 12
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            textFormat: Text.PlainText

                            MouseArea {
                                anchors.fill: parent
                                enabled: widgetCard.modelData.kind === "app"
                                    && !!widgetCard.appInfo?.desktopId
                                    && !root.editing
                                    && !drag.active
                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                onClicked: widgetCard.openTarget("", true)
                            }
                        }
                    }

                    Text {
                        Layout.fillWidth: true
                        text: widgetCard.modelData.kind === "clock"
                            ? `${Time.hourStr}:${Time.minuteStr}`
                            : widgetCard.modelData.kind === "media"
                                ? (Players.active?.metadata["xesam:title"] || Tr.tr("Nothing playing"))
                                : widgetCard.appHeadline
                        color: Quiet.ink
                        font.pixelSize: widgetCard.modelData.kind === "clock" ? 34 : 17
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: widgetCard.modelData.kind === "clock"
                            || (widgetCard.modelData.kind === "media" && !!Players.active)
                            || (widgetCard.modelData.kind === "app" && widgetCard.appSubline.length > 0)
                        text: widgetCard.modelData.kind === "clock"
                            ? Time.format("dddd, MMMM d")
                            : widgetCard.modelData.kind === "media"
                                ? (Players.active?.metadata["xesam:artist"] || "")
                                : widgetCard.appSubline
                        color: Quiet.dim
                        font.pixelSize: 12
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Repeater {
                        model: widgetCard.modelData.kind === "app"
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
                        visible: widgetCard.modelData.kind === "media" && !!Players.active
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
                        visible: widgetCard.modelData.kind === "app" && widgetCard.availableActions.length > 0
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
                                    enabled: !appRefresh.running && !drag.active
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
                visible: root.editing && widgetCard.modelData.kind === "app"
                    && (widgetCard.appInfo?.sizes?.length ?? 0) > 1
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
                                text: root.catalogError || Tr.tr("No matching widgets")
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
                                        readonly property string chosenSize: root.selectedPreviewSize(modelData)
                                        readonly property bool isSmall: chosenSize === "small"
                                        readonly property real cardW: isSmall ? 228 : Math.min(472, previewGrid.width)
                                        readonly property real cardH: chosenSize === "large" ? 272 : (chosenSize === "medium" ? 190 : 162)
                                        readonly property var liveSnap: root.previewSnapshots[modelData.key] ?? null
                                        readonly property var sampleSnap: root.sampleSnapshot(modelData)
                                        readonly property var effectiveSnap: liveSnap ?? sampleSnap
                                        readonly property string previewHeadline: root.headlineFor(
                                            modelData.label,
                                            effectiveSnap,
                                            modelData.appName
                                        )
                                        readonly property string previewSubline: root.sublineFor(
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
                                            if (modelData.kind === "app")
                                                root.addAppWidget(modelData.appId, modelData.widgetId, chosenSize);
                                            else
                                                root.addWidget(modelData.kind);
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

                                                ColumnLayout {
                                                    anchors.fill: parent
                                                    anchors.margins: 15
                                                    spacing: 4

                                                    RowLayout {
                                                        Layout.fillWidth: true
                                                        spacing: 6

                                                        Image {
                                                            visible: previewTile.modelData.kind === "app" && !!previewTile.modelData.iconSource
                                                            Layout.preferredWidth: 14
                                                            Layout.preferredHeight: 14
                                                            source: previewTile.modelData.iconSource ?? ""
                                                            sourceSize: Qt.size(28, 28)
                                                            fillMode: Image.PreserveAspectFit
                                                            smooth: true
                                                        }

                                                        Text {
                                                            Layout.fillWidth: true
                                                            text: previewTile.modelData.kind === "clock"
                                                                ? Tr.tr("Clock")
                                                                : previewTile.modelData.kind === "media"
                                                                    ? Tr.tr("Now Playing")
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
                                                        text: previewTile.modelData.kind === "clock"
                                                            ? `${Time.hourStr}:${Time.minuteStr}`
                                                            : previewTile.modelData.kind === "media"
                                                                ? (Players.active?.metadata["xesam:title"] || Tr.tr("Nothing playing"))
                                                                : previewTile.previewHeadline
                                                        color: Quiet.ink
                                                        font.pixelSize: previewTile.modelData.kind === "clock" ? 34 : 17
                                                        font.weight: Font.DemiBold
                                                        elide: Text.ElideRight
                                                        textFormat: Text.PlainText
                                                    }

                                                    Text {
                                                        Layout.fillWidth: true
                                                        visible: previewTile.modelData.kind === "clock"
                                                            || previewTile.modelData.kind === "media"
                                                            || previewTile.previewSubline.length > 0
                                                        text: previewTile.modelData.kind === "clock"
                                                            ? Time.format("dddd, MMMM d")
                                                            : previewTile.modelData.kind === "media"
                                                                ? (Players.active?.metadata["xesam:artist"] || Tr.tr("Media playback"))
                                                                : previewTile.previewSubline
                                                        color: Quiet.dim
                                                        font.pixelSize: 12
                                                        elide: Text.ElideRight
                                                        textFormat: Text.PlainText
                                                    }

                                                    Repeater {
                                                        model: previewTile.modelData.kind === "app" ? previewTile.previewRows : []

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
                                                        visible: previewTile.modelData.kind === "media"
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
                                                        visible: previewTile.modelData.kind === "app"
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

                                        Row {
                                            visible: (previewTile.modelData.sizes?.length ?? 0) > 1
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            spacing: 6

                                            Repeater {
                                                model: previewTile.modelData.sizes ?? []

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
