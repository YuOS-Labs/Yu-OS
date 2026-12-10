pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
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

    readonly property string screenName: screen?.name ?? ""
    readonly property real widgetWidth: Math.max(1, Math.min(236, width - 24))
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
            for (const widget of (app.widgets ?? [])) {
                items.push({
                    kind: "app",
                    appId: app.id,
                    appName: app.name?.en ?? app.id,
                    widgetId: widget.id,
                    label: widget.label?.en ?? widget.id,
                    sizes: widget.sizes ?? [],
                    size: widget.sizes?.[0] ?? "small",
                    desktopId: widget.desktop_id ?? "",
                    actions: widget.actions ?? []
                });
            }
        }
        return items;
    }
    readonly property var galleryItems: [
        { kind: "clock", title: Tr.tr("Clock"), detail: Tr.tr("Time and date") },
        { kind: "media", title: Tr.tr("Now Playing"), detail: Tr.tr("Control active media") },
        ...appWidgetItems.map(widget => Object.assign({}, widget, {
            title: widget.label,
            detail: widget.appName
        }))
    ]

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

    focus: galleryVisible
    Keys.onEscapePressed: galleryVisible = false
    onGalleryVisibleChanged: {
        if (galleryVisible) {
            catalogError = "";
            catalogRead.running = true;
        }
    }

    Process {
        id: catalogRead

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/desktop_control.py"), "widget-catalog"]
        stdout: StdioCollector { id: catalogResult }

        onExited: exitCode => {
            let reply = null;
            try {
                reply = JSON.parse(catalogResult.text);
            } catch (error) {
                console.warn("Invalid desktop widget catalog response:", error);
            }
            if (exitCode === 0 && Array.isArray(reply?.result?.apps)) {
                root.appCatalog = reply.result;
                root.catalogError = "";
            } else {
                root.catalogError = typeof reply?.error === "string"
                    ? reply.error : Tr.tr("Widgets could not be loaded.");
            }
        }
    }

    Repeater {
        model: root.widgets

        delegate: Rectangle {
            id: widgetCard

            required property var modelData
            property var snapshot: null
            property var callAction: null
            property string openUri: ""
            property bool openHome: false
            property string snapshotError: ""
            readonly property var appInfo: modelData.kind === "app"
                ? root.widgetInfo(modelData.appId, modelData.widgetId)
                : null
            readonly property var availableActions: (snapshot?.actions ?? []).filter(action =>
                appInfo?.actions?.some(declared => declared.id === action.id) ?? false
            )
            readonly property string size: modelData.kind === "app" ? (modelData.size ?? "small") : "small"
            readonly property real savedX: Math.max(12, Math.min(root.width - width - 12, Number(modelData.x) || 24))
            readonly property real savedY: Math.max(72, Math.min(root.height - height - 12, Number(modelData.y) || 84))

            x: savedX
            y: savedY
            width: size === "small" ? root.widgetWidth : Math.min(484, root.width - 24)
            height: modelData.kind === "clock" ? 132
                : modelData.kind !== "app" ? 152
                    : size === "large" ? 340 : size === "medium" ? 244 : 204
            radius: 18
            color: Quiet.panel
            border.width: root.editing ? 2 : 1
            border.color: root.editing ? Quiet.accent : Quiet.floatingLine
            z: drag.active ? 10 : 1

            DragHandler {
                id: drag

                target: widgetCard
                enabled: root.editing
                onActiveChanged: {
                    if (!active)
                        root.moveWidget(widgetCard.modelData.id, widgetCard.x, widgetCard.y, widgetCard.width, widgetCard.height);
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

            function refreshSnapshot(): void {
                if (modelData.kind !== "app" || appRefresh.running)
                    return;
                callAction = null;
                appRefresh.running = true;
            }

            function invokeAction(action: var): void {
                if (appRefresh.running)
                    return;
                openUri = "";
                openHome = false;
                callAction = action;
                appRefresh.running = true;
            }

            function openTarget(uri: string, home = false): void {
                if (appRefresh.running || !appInfo?.desktopId)
                    return;
                callAction = null;
                openUri = uri;
                openHome = home;
                appRefresh.running = true;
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
                stdout: StdioCollector { id: appResult }
                onStarted: write(JSON.stringify(widgetCard.callAction
                    ? {
                        action_id: widgetCard.callAction.id,
                        arguments: widgetCard.callAction.arguments ?? {}
                    }
                    : widgetCard.openHome
                        ? { open_home: true, arguments: {} }
                        : widgetCard.openUri
                            ? { open_uri: widgetCard.openUri, arguments: {} }
                            : { arguments: {} }) + "\n")
                onExited: exitCode => {
                    let reply = null;
                    try {
                        reply = JSON.parse(appResult.text);
                    } catch (error) {
                        console.warn("Invalid App widget response:", error);
                    }
                    if (exitCode === 0 && reply?.ok
                            && widgetCard.callAction === null
                            && !widgetCard.openHome
                            && !widgetCard.openUri) {
                        widgetCard.snapshot = reply.result;
                        widgetCard.snapshotError = "";
                    } else if (exitCode === 0 && reply?.ok
                            && (widgetCard.openHome || widgetCard.openUri)) {
                        widgetCard.snapshotError = "";
                    } else if (exitCode === 0 && reply?.ok) {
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

            Timer {
                id: snapshotTimer

                running: widgetCard.modelData.kind === "app"
                repeat: true
                interval: Math.max(30, Number(widgetCard.snapshot?.refresh_seconds) || 300) * 1000
                triggeredOnStart: true
                onTriggered: widgetCard.refreshSnapshot()
            }

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 16
                spacing: 4

                Text {
                    Layout.fillWidth: true
                    text: widgetCard.modelData.kind === "clock"
                        ? Tr.tr("Clock")
                        : widgetCard.modelData.kind === "media"
                            ? Tr.tr("Now Playing")
                            : (widgetCard.appInfo?.label ?? widgetCard.modelData.widgetId)
                    color: Quiet.dim
                    font.pixelSize: 12
                    elide: Text.ElideRight
                    textFormat: Text.PlainText

                    MouseArea {
                        anchors.fill: parent
                        enabled: widgetCard.modelData.kind === "app"
                            && !!widgetCard.appInfo?.desktopId
                            && !root.editing
                        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                        onClicked: widgetCard.openTarget("", true)
                    }
                }

                Text {
                    Layout.fillWidth: true
                    text: widgetCard.modelData.kind === "clock"
                        ? `${Time.hourStr}:${Time.minuteStr}`
                        : widgetCard.modelData.kind === "media"
                            ? (Players.active?.metadata["xesam:title"] || Tr.tr("Nothing playing"))
                            : (widgetCard.snapshot?.title ?? (widgetCard.snapshotError
                                ? Tr.tr("Unavailable") : Tr.tr("Loading...")))
                    color: Quiet.ink
                    font.pixelSize: widgetCard.modelData.kind === "clock" ? 34 : 19
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }

                Text {
                    Layout.fillWidth: true
                    visible: widgetCard.modelData.kind === "clock"
                        || (widgetCard.modelData.kind === "media" && !!Players.active)
                        || (widgetCard.modelData.kind === "app"
                            && (!!widgetCard.snapshot?.detail || !!widgetCard.snapshotError))
                    text: widgetCard.modelData.kind === "clock"
                        ? Time.format("dddd, MMMM d")
                        : widgetCard.modelData.kind === "media"
                            ? (Players.active?.metadata["xesam:artist"] || "")
                            : (widgetCard.snapshotError || widgetCard.snapshot?.detail || "")
                    color: Quiet.dim
                    font.pixelSize: 13
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }

                Repeater {
                    model: widgetCard.modelData.kind === "app"
                        ? (widgetCard.snapshot?.items ?? []).slice(
                            0,
                            widgetCard.size === "large" ? 8 : widgetCard.size === "medium" ? 5 : 3
                        )
                        : []

                    delegate: ColumnLayout {
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: 1

                        Text {
                            Layout.fillWidth: true
                            text: modelData.title
                            color: Quiet.ink
                            font.pixelSize: 12
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        Text {
                            Layout.fillWidth: true
                            visible: !!modelData.detail
                            text: modelData.detail ?? ""
                            color: Quiet.dim
                            font.pixelSize: 11
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        MouseArea {
                            anchors.fill: parent
                            enabled: typeof modelData.link === "string" && !root.editing
                            cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                            onClicked: widgetCard.openTarget(modelData.link)
                        }
                    }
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
                            implicitHeight: 28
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

                        RowLayout {
                            visible: widgetCard.modelData.kind === "app" && widgetCard.availableActions.length > 0
                            spacing: 6
                            Layout.fillWidth: true

                            Repeater {
                                model: widgetCard.availableActions

                                delegate: Rectangle {
                                    required property var modelData
                                    readonly property var declaration: widgetCard.appInfo?.actions?.find(
                                        action => action.id === modelData.id
                                    )

                                    Layout.fillWidth: true
                                    implicitHeight: 28
                                    radius: 8
                                    color: Quiet.selected

                                    Text {
                                        anchors.fill: parent
                                        anchors.leftMargin: 6
                                        anchors.rightMargin: 6
                                        text: parent.declaration?.label?.en ?? modelData.id
                                        color: Quiet.ink
                                        font.pixelSize: 11
                                        elide: Text.ElideRight
                                        horizontalAlignment: Text.AlignHCenter
                                        verticalAlignment: Text.AlignVCenter
                                        textFormat: Text.PlainText
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        enabled: !appRefresh.running
                                        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                        onClicked: widgetCard.invokeAction(modelData)
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Rectangle {
                visible: root.editing
                anchors.top: parent.top
                anchors.right: parent.right
                anchors.margins: 6
                width: 24
                height: 24
                radius: 12
                color: Quiet.pressed

                Text {
                    anchors.centerIn: parent
                    text: "×"
                    color: Quiet.ink
                    font.pixelSize: 18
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
                anchors.left: parent.left
                anchors.margins: 6
                width: 52
                height: 24
                radius: 12
                color: Quiet.pressed

                Text {
                    anchors.centerIn: parent
                    text: widgetCard.size
                    color: Quiet.ink
                    font.pixelSize: 10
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

    Rectangle {
        id: gallery

        visible: root.galleryVisible
        z: 20
        width: Math.max(1, Math.min(520, root.width - 32))
        height: 198
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 24
        radius: 20
        color: Quiet.panel
        border.width: 1
        border.color: Quiet.floatingLine

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 16
            spacing: 12

            RowLayout {
                Layout.fillWidth: true

                Text {
                    Layout.fillWidth: true
                    text: Tr.tr("Add Widgets")
                    color: Quiet.ink
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                }

                Text {
                    text: Tr.tr("Close")
                    color: Quiet.dim
                    font.pixelSize: 12

                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -8
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.galleryVisible = false
                    }
                }
            }

            ListView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                orientation: ListView.Horizontal
                spacing: 10
                clip: true
                model: root.galleryItems

                delegate: Rectangle {
                    required property var modelData

                    width: 220
                    height: ListView.view.height
                    radius: 14
                    color: Quiet.field
                    border.width: 1
                    border.color: Quiet.line

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 14
                        spacing: 6

                        Text {
                            Layout.fillWidth: true
                            text: modelData.title
                            color: Quiet.ink
                            font.pixelSize: 14
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            text: modelData.detail
                            color: Quiet.dim
                            font.pixelSize: 12
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        Text {
                            text: Tr.tr("Add")
                            color: Quiet.accent
                            font.pixelSize: 12
                            font.weight: Font.DemiBold
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            if (modelData.kind === "app")
                                root.addAppWidget(modelData.appId, modelData.widgetId, modelData.size);
                            else
                                root.addWidget(modelData.kind);
                            root.galleryVisible = false;
                            root.editing = true;
                        }
                    }
                }
            }
        }
    }
}
