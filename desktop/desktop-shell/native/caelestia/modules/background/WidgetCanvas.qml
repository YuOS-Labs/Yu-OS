pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Controls.Basic
import Quickshell
import Caelestia.I18n
import qs.services
import qs.modules.background.widgets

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
    // The clock widget open in the editor.
    property string customizeId: ""
    property real menuX: 0
    property real menuY: 0

    readonly property bool dragging: activeDragCount > 0
    readonly property var customizeEntry: widgets.find(widget => widget.id === customizeId) ?? null
    readonly property bool customizing: customizeEntry !== null
    readonly property var menuWidget: widgets.find(w => w.id === menuWidgetId) ?? null
    readonly property string menuWidgetKey: menuWidget ? WidgetHub.keyForDesktopEntry(menuWidget) : ""
    readonly property var menuWidgetMeta: menuWidgetKey ? WidgetHub.itemByKey(menuWidgetKey) : null
    readonly property bool menuOpen: menuWidgetId.length > 0 && menuWidget !== null
    readonly property var menuWidgetSizes: menuWidgetMeta?.sizes ?? ["small"]
    readonly property string screenName: screen?.name ?? ""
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

    function openContextMenu(widgetId: string, px: real, py: real): void {
        menuWidgetId = widgetId;
        menuX = Math.max(12, Math.min(width - 216, px));
        menuY = Math.max(12, Math.min(height - 260, py));
    }

    function closeContextMenu(): void {
        menuWidgetId = "";
    }

    function selectedPreviewSize(item: var): string {
        const chosen = previewSizes[item.key];
        const sizes = item.sizes ?? ["small"];
        return (chosen && sizes.includes(chosen)) ? chosen : item.size;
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
        const card = WidgetHub.cardSize(WidgetHub.sizeOf(widget));
        return {
            x: Math.max(12, Math.min(width - card.width - 12, Number(widget?.x) || 24)),
            y: Math.max(72, Math.min(height - card.height - 12, Number(widget?.y) || 84)),
            width: card.width,
            height: card.height
        };
    }

    function addUnifiedWidget(key: string, size: string): void {
        const id = WidgetHub.addToDesktop(key, size, screenName, width, height);
        if (id && key === "world_clock")
            customizeId = id;
    }

    function removeWidget(id: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.filter(widget => widget?.id !== id));
    }

    function updateWidget(id: string, patch: var): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.map(widget =>
            widget?.id === id ? Object.assign({}, widget, patch) : widget
        ));
    }

    function resizeWidget(id: string): void {
        const widget = widgets.find(item => item.id === id);
        const sizes = WidgetHub.itemByKey(WidgetHub.keyForDesktopEntry(widget)).sizes;
        updateWidget(id, { size: sizes[(sizes.indexOf(WidgetHub.sizeOf(widget)) + 1) % sizes.length] });
    }

    // Lines a dropped card up with its neighbours when it lands close enough.
    function aligned(value: real, length: real, spans: var): real {
        const gap = WidgetHub.cardGap;
        const edges = [].concat(...spans.map(([start, size]) => [start, start + size - length, start + size + gap, start - gap - length]));
        const near = edges.reduce((best, edge) => Math.abs(edge - value) < Math.abs(best - value) ? edge : best, Infinity);
        return Math.abs(near - value) < 16 ? near : value;
    }

    function moveWidget(id: string, x: real, y: real, itemWidth: real, itemHeight: real): void {
        const others = widgets.filter(widget => widget.id !== id).map(cardRect);
        const left = aligned(x, itemWidth, others.map(rect => [rect.x, rect.width]));
        const top = aligned(y, itemHeight, others.map(rect => [rect.y, rect.height]));
        updateWidget(id, {
            x: Math.max(12, Math.min(width - itemWidth - 12, Math.round(left))),
            y: Math.max(72, Math.min(height - itemHeight - 12, Math.round(top)))
        });
    }

    focus: galleryVisible || menuOpen || customizing
    Keys.onEscapePressed: {
        if (menuOpen) {
            closeContextMenu();
        } else if (customizing) {
            customizeId = "";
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
        // Keyed by id, so editing one card never rebuilds the others.
        model: ScriptModel {
            values: root.widgets.map(widget => widget.id)
        }

        delegate: Item {
            id: widgetCard

            required property string modelData
            property var entry: null
            property bool dragActive: false
            readonly property var liveEntry: root.widgets.find(widget => widget.id === modelData) ?? null
            readonly property string wkey: WidgetHub.keyForDesktopEntry(entry)
            readonly property var appInfo: WidgetHub.itemByKey(wkey)
            readonly property string size: WidgetHub.sizeOf(entry)
            readonly property var rect: root.cardRect(entry)
            readonly property real savedX: rect.x
            readonly property real savedY: rect.y

            function openTarget(uri: string): void {
                if (entry.kind === "app")
                    WidgetHub.openAppTarget(entry.appId, entry.widgetId, uri, !uri);
                else if (appInfo?.desktopId)
                    Quiet.activate(appInfo.desktopId);
            }

            onLiveEntryChanged: {
                if (liveEntry)
                    entry = liveEntry;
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
                    duration: Motion.ms(120)
                    easing.type: Easing.OutCubic
                }
            }

            DragHandler {
                id: drag

                target: widgetCard
                enabled: !root.galleryVisible && !root.menuOpen && !root.customizing
                acceptedButtons: Qt.LeftButton
                onActiveChanged: {
                    if (active && !widgetCard.dragActive) {
                        widgetCard.dragActive = true;
                        root.activeDragCount += 1;
                        root.closeContextMenu();
                    } else if (!active && widgetCard.dragActive) {
                        widgetCard.dragActive = false;
                        root.activeDragCount = Math.max(0, root.activeDragCount - 1);
                        root.moveWidget(widgetCard.modelData, widgetCard.x, widgetCard.y, widgetCard.width, widgetCard.height);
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

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                pressAndHoldInterval: 350
                cursorShape: drag.active ? Qt.ClosedHandCursor : Qt.ArrowCursor
                onPressed: mouse => {
                    if (mouse.button === Qt.RightButton) {
                        root.openContextMenu(widgetCard.modelData, widgetCard.x + mouse.x, widgetCard.y + mouse.y);
                    } else if (root.menuOpen) {
                        root.closeContextMenu();
                        mouse.accepted = false;
                    }
                }
                onClicked: mouse => {
                    if (mouse.button === Qt.LeftButton && !root.editing)
                        widgetCard.openTarget("");
                }
                onPressAndHold: mouse => {
                    if (mouse.button === Qt.LeftButton && !drag.active)
                        root.editing = true;
                }
            }

            WidgetCard {
                anchors.fill: parent
                wkey: widgetCard.wkey
                size: widgetCard.size
                entry: widgetCard.entry
                snapshot: WidgetHub.snapshots[widgetCard.wkey] ?? null
                error: WidgetHub.snapshotErrors[widgetCard.wkey] ?? ""
                lifted: drag.active
                outlined: root.editing || drag.active || root.menuWidgetId === widgetCard.modelData
                enabled: !root.editing && !drag.active
                onOpened: uri => widgetCard.openTarget(uri)
                onInvoked: action => WidgetHub.invokeAppAction(widgetCard.entry.appId, widgetCard.entry.widgetId, action)
            }

            Badge {
                visible: root.editing
                x: -8
                y: -8
                icon: "remove"
                onTriggered: root.removeWidget(widgetCard.modelData)
            }

            Badge {
                visible: root.editing && WidgetHub.isClock(widgetCard.wkey)
                anchors.right: parent.right
                y: -8
                anchors.rightMargin: -8
                icon: "palette"
                onTriggered: root.customizeId = widgetCard.modelData
            }

            Badge {
                visible: root.editing && (widgetCard.appInfo?.sizes?.length ?? 0) > 1
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: -8
                icon: "open_in_full"
                onTriggered: root.resizeWidget(widgetCard.modelData)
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
                    visible: WidgetHub.isClock(root.menuWidgetKey)
                    width: parent.width
                    height: 30
                    radius: 6
                    color: customizeMenuMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: Tr.tr("Customize Clock...")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: customizeMenuMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            root.customizeId = root.menuWidgetId;
                            root.closeContextMenu();
                            root.forceActiveFocus();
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
                        readonly property bool isCurrent: WidgetHub.sizeOf(root.menuWidget) === modelData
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
                                    root.updateWidget(root.menuWidget.id, { size: menuSizeRow.modelData });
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
                    visible: root.menuWidgetKey.length > 0 && !root.menuWidgetMeta?.desktopOnly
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
        width: Math.max(360, Math.min(884, root.width - 48))
        height: Math.max(320, Math.min(620, root.height - 96))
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
                                    model: root.galleryVisible ? root.previewItems : []

                                    delegate: Column {
                                        id: previewTile

                                        required property var modelData
                                        readonly property string wkey: modelData.key
                                        readonly property string chosenSize: root.selectedPreviewSize(modelData)
                                        readonly property bool inDock: WidgetHub.isInDock(wkey)
                                        readonly property bool onDesktop: WidgetHub.isOnDesktop(wkey, root.screenName)

                                        function triggerAdd(): void {
                                            root.addUnifiedWidget(wkey, chosenSize);
                                            root.galleryVisible = false;
                                            root.editing = !root.customizing;
                                        }

                                        // A wide tile spans two narrow ones, which keeps the columns straight.
                                        width: chosenSize === "small" ? 186 : 392
                                        spacing: 10

                                        Item {
                                            anchors.horizontalCenter: parent.horizontalCenter
                                            width: previewCard.implicitWidth
                                            height: previewCard.implicitHeight

                                            WidgetCard {
                                                id: previewCard

                                                anchors.fill: parent
                                                enabled: false
                                                wkey: previewTile.wkey
                                                size: previewTile.chosenSize
                                                snapshot: WidgetHub.snapshots[previewTile.wkey] ?? WidgetHub.sampleSnapshot(previewTile.wkey)
                                                outlined: cardMouse.containsMouse
                                            }

                                            MouseArea {
                                                id: cardMouse

                                                anchors.fill: parent
                                                hoverEnabled: true
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: previewTile.triggerAdd()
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
                                                        font.pixelSize: 11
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
                                                    font.pixelSize: 11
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
                                                visible: !previewTile.modelData.desktopOnly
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
                                                    font.pixelSize: 11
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

    Loader {
        z: 25
        active: root.customizing
        anchors.centerIn: parent

        sourceComponent: ClockEditor {
            entry: root.customizeEntry
            onChanged: patch => root.updateWidget(root.customizeId, patch)
            onClosed: root.customizeId = ""
        }
    }

    component Badge: Rectangle {
        id: badge

        property string icon

        signal triggered

        width: 26
        height: 26
        radius: 13
        color: Quiet.light ? "#ffffff" : "#2b303d"
        border.width: 1
        border.color: Quiet.floatingLine

        Symbol {
            anchors.centerIn: parent
            text: badge.icon
            size: 16
            color: Quiet.ink
        }

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: badge.triggered()
        }
    }
}
