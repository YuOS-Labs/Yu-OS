pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls.Basic
import Quickshell
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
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
    // The clock widget open in the editor, and the clock in it to start with.
    property string customizeId: ""
    property int customizeClock: -1
    // Only that clock's city is being changed.
    property bool customizeCity: false
    // The clock under the pointer when the menu opened.
    property int menuClock: -1
    // The cards on screen by id. A card that was removed stays while it falls to dust.
    property var cards: []
    property bool settled: false

    readonly property bool dragging: activeDragCount > 0
    readonly property var customizeEntry: widgets.find(widget => widget.id === customizeId) ?? null
    readonly property bool customizing: customizeEntry !== null
    // The widget the menu is about, which outlasts it while the menu fades out.
    property var menuWidget: null
    readonly property string menuWidgetKey: menuWidget ? WidgetHub.keyForDesktopEntry(menuWidget) : ""
    readonly property var menuWidgetMeta: menuWidgetKey ? WidgetHub.itemByKey(menuWidgetKey) : null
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

    function customize(id: string, clock: int, city: bool): void {
        customizeClock = clock;
        customizeCity = city;
        customizeId = id;
    }

    function addUnifiedWidget(key: string, size: string): void {
        const id = WidgetHub.addToDesktop(key, size, screenName, width, height);
        if (id && key === "world_clock")
            customize(id, -1, false);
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

    focus: true
    Keys.onEscapePressed: editing = false
    onGalleryVisibleChanged: {
        WidgetHub.previewActive = galleryVisible;
        if (galleryVisible) {
            WidgetHub.reloadCatalog();
            Qt.callLater(queuePreviewSnapshots);
        }
    }
    onWidgetsChanged: {
        const now = widgets.map(widget => widget.id);
        cards = [...now, ...(Motion.reduced ? [] : cards.filter(id => !now.includes(id)))];
    }
    onPreviewItemsChanged: Qt.callLater(queuePreviewSnapshots)

    // Cards that are already there at login do not grow in.
    Timer {
        interval: 1500
        running: true
        onTriggered: root.settled = true
    }

    Repeater {
        // Keyed by id, so editing one card never rebuilds the others.
        model: ScriptModel {
            values: root.cards
        }

        delegate: Item {
            id: widgetCard

            required property string modelData
            property var entry: null
            property bool held: false
            property point grabbed
            readonly property var liveEntry: root.widgets.find(widget => widget.id === modelData) ?? null
            readonly property bool leaving: liveEntry === null
            readonly property string wkey: WidgetHub.keyForDesktopEntry(entry)
            readonly property var appInfo: WidgetHub.itemByKey(wkey)
            readonly property string size: WidgetHub.sizeOf(entry)
            readonly property var rect: root.cardRect(entry)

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

            x: left.value
            y: top.value
            width: wide.value
            height: tall.value
            z: drag.active ? 10 : 1
            scale: (drag.active ? 1.03 : 1) * enter.value
            enabled: !leaving
            Component.onDestruction: {
                if (held)
                    root.activeDragCount = Math.max(0, root.activeDragCount - 1);
            }

            Behavior on scale {
                enabled: !enter.running
                NumberAnimation {
                    duration: Motion.ms(140)
                    easing.type: Easing.OutCubic
                }
            }

            // Dropped, it carries on the way it was thrown and settles where it belongs.
            Spring {
                id: left

                target: widgetCard.rect.x
                stiffness: 300
                damping: 25
                animated: root.settled
            }

            Spring {
                id: top

                target: widgetCard.rect.y
                stiffness: 300
                damping: 25
                animated: root.settled
            }

            Spring {
                id: wide

                target: widgetCard.rect.width
                stiffness: 300
                damping: 25
                animated: root.settled
            }

            Spring {
                id: tall

                target: widgetCard.rect.height
                stiffness: 300
                damping: 25
                animated: root.settled
            }

            Spring {
                id: enter

                value: root.settled && !Motion.reduced ? 0.7 : 1
                target: 1
                stiffness: 360
                damping: 24
                precision: 0.002
            }

            DragHandler {
                id: drag

                target: null
                enabled: !root.customizing
                acceptedButtons: Qt.LeftButton
                onActiveChanged: {
                    if (active) {
                        left.running = top.running = false;
                        widgetCard.grabbed = Qt.point(left.value, top.value);
                        widgetCard.held = true;
                        root.activeDragCount += 1;
                    } else if (widgetCard.held) {
                        widgetCard.held = false;
                        root.activeDragCount = Math.max(0, root.activeDragCount - 1);
                        root.moveWidget(widgetCard.modelData, left.value, top.value, widgetCard.width, widgetCard.height);
                        for (const [edge, speed] of [[left, centroid.velocity.x], [top, centroid.velocity.y]]) {
                            edge.velocity = Math.max(-1600, Math.min(1600, speed));
                            edge.running = !Motion.reduced;
                        }
                    }
                }
                onTranslationChanged: {
                    if (!widgetCard.held)
                        return;
                    left.value = widgetCard.grabbed.x + activeTranslation.x;
                    top.value = widgetCard.grabbed.y + activeTranslation.y;
                }
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                pressAndHoldInterval: 350
                cursorShape: drag.active ? Qt.ClosedHandCursor : widgetCard.wkey === "world_clock" ? Qt.PointingHandCursor : Qt.ArrowCursor
                onPressed: mouse => {
                    if (mouse.button === Qt.RightButton) {
                        root.menuWidgetId = widgetCard.modelData;
                        root.menuWidget = widgetCard.entry;
                        root.menuClock = face.clockAt(mouse.x, mouse.y);
                        widgetMenu.open(widgetCard.x + mouse.x, widgetCard.y + mouse.y);
                    }
                }
                onClicked: mouse => {
                    if (mouse.button !== Qt.LeftButton || root.editing)
                        return;
                    if (widgetCard.wkey === "world_clock")
                        root.customize(widgetCard.modelData, face.clockAt(mouse.x, mouse.y), true);
                    else
                        widgetCard.openTarget("");
                }
                onPressAndHold: mouse => {
                    if (mouse.button === Qt.LeftButton && !drag.active)
                        root.editing = true;
                }
            }

            WidgetCard {
                id: face

                anchors.fill: parent
                wkey: widgetCard.wkey
                size: widgetCard.size
                entry: widgetCard.entry
                snapshot: WidgetHub.snapshots[widgetCard.wkey] ?? null
                error: WidgetHub.snapshotErrors[widgetCard.wkey] ?? ""
                lifted: drag.active
                outlined: root.editing || drag.active || (widgetMenu.shown && root.menuWidgetId === widgetCard.modelData)
                enabled: !root.editing && !drag.active
                onOpened: uri => widgetCard.openTarget(uri)
                onInvoked: action => WidgetHub.invokeAppAction(widgetCard.entry.appId, widgetCard.entry.widgetId, action)
            }

            Loader {
                active: widgetCard.leaving

                sourceComponent: ShaderEffect {
                    readonly property real uProgress: dust.progress
                    readonly property real uPad: 64
                    readonly property vector2d uSize: Qt.vector2d(width, height)
                    readonly property var source: ShaderEffectSource {
                        sourceItem: face
                        hideSource: true
                        live: false
                    }

                    x: -uPad
                    y: -uPad
                    width: widgetCard.width + 2 * uPad
                    height: widgetCard.height + 2 * uPad
                    fragmentShader: Qt.resolvedUrl("../../assets/shaders/dust.frag.qsb")
                }
            }

            NumberAnimation {
                id: dust

                property real progress: 0

                running: widgetCard.leaving
                target: dust
                property: "progress"
                from: 0
                to: 1
                duration: Motion.ms(700)
                onFinished: root.cards = root.cards.filter(id => id !== widgetCard.modelData)
            }

            Badge {
                shown: root.editing && !widgetCard.leaving
                x: -8
                y: -8
                drawing: "M4 8 H12"
                onTriggered: root.removeWidget(widgetCard.modelData)
            }

            Badge {
                shown: root.editing && !widgetCard.leaving && WidgetHub.isClock(widgetCard.wkey)
                anchors.right: parent.right
                y: -8
                anchors.rightMargin: -8
                drawing: "M10.6 3.4 L12.6 5.4 L6 12 L3.4 12.6 L4 10 Z"
                onTriggered: root.customize(widgetCard.modelData, -1, false)
            }

            Badge {
                shown: root.editing && !widgetCard.leaving && (widgetCard.appInfo?.sizes?.length ?? 0) > 1
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: -8
                drawing: "M9 3.5 H12.5 V7 M12.5 3.5 L8.8 7.2 M7 12.5 H3.5 V9 M3.5 12.5 L7.2 8.8"
                onTriggered: root.resizeWidget(widgetCard.modelData)
            }
        }
    }

    PointerMenu {
        id: widgetMenu

        screen: root.screen
        menuWidth: 200

        MenuRow {
            label: root.editing ? Tr.tr("Done Editing") : Tr.tr("Edit Widgets")
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                root.editing = !root.editing;
            }
        }
        MenuRow {
            visible: root.menuWidgetKey === "world_clock"
            label: Tr.tr("Change City...")
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                root.customize(root.menuWidgetId, root.menuClock, true);
            }
        }
        MenuRow {
            visible: WidgetHub.isClock(root.menuWidgetKey)
            label: Tr.tr("Customize Clock...")
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                root.customize(root.menuWidgetId, root.menuWidgetKey === "world_clock" ? root.menuClock : -1, false);
            }
        }
        MenuRow {
            label: Tr.tr("Add Widgets...")
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                root.galleryVisible = true;
            }
        }
        MenuLine {
            visible: root.menuWidgetSizes.length > 1
        }
        Repeater {
            model: root.menuWidgetSizes.length > 1 ? root.menuWidgetSizes : []

            MenuRow {
                required property string modelData

                label: modelData === "large" ? Tr.tr("Large") : modelData === "medium" ? Tr.tr("Medium") : Tr.tr("Small")
                checked: WidgetHub.sizeOf(root.menuWidget) === modelData
                highlight: widgetMenu.highlight
                onClicked: {
                    widgetMenu.close();
                    root.updateWidget(root.menuWidgetId, { size: modelData });
                }
            }
        }
        MenuLine {}
        MenuRow {
            visible: root.menuWidgetKey !== "" && !root.menuWidgetMeta?.desktopOnly
            label: WidgetHub.isInDock(root.menuWidgetKey) ? Tr.tr("Remove from Dock") : Tr.tr("Pin to Dock")
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                WidgetHub.toggleInDock(root.menuWidgetKey);
            }
        }
        MenuRow {
            label: Tr.tr("Remove Widget")
            ink: Quiet.light ? "#d92d20" : "#ff6961"
            highlight: widgetMenu.highlight
            onClicked: {
                widgetMenu.close();
                root.removeWidget(root.menuWidgetId);
            }
        }
    }

    // The gallery and the clock editor on one piece of glass, which changes shape between them.
    Sheet {
        id: sheet

        // What it shows, which stays there while it fades out.
        property string page: "gallery"
        property var clock: null

        name: "yuos-widget-gallery"
        screen: root.screen
        shown: root.galleryVisible || root.customizing
        modal: true
        panelWidth: page === "clock" ? 752 : gallery.width
        panelHeight: page === "clock" ? 508 : gallery.height
        onShownChanged: {
            if (shown && root.galleryVisible)
                searchInput.forceActiveFocus();
        }
        onPressedOutside: rejected()
        onRejected: {
            root.galleryVisible = false;
            root.customizeId = "";
        }

        Binding on page {
            when: sheet.shown
            restoreMode: Binding.RestoreNone
            value: root.customizing ? "clock" : "gallery"
        }

        Binding on clock {
            when: root.customizing
            restoreMode: Binding.RestoreNone
            value: root.customizeEntry
        }

        Item {
            id: gallery

            anchors.centerIn: parent
            width: Math.max(360, Math.min(884, root.width - 48))
            height: Math.max(320, Math.min(620, root.height - 96))
            opacity: sheet.page === "gallery" ? 1 : 0
            visible: opacity > 0

            Behavior on opacity {
                NumberAnimation {
                    duration: Motion.ms(120)
                }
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

                                ControlIcon {
                                    size: 14
                                    color: Quiet.dim
                                    drawing: "M7 2.5 A4.5 4.5 0 1 1 6.99 2.5 M10.4 10.4 L13.6 13.6"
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
                                        Keys.onEscapePressed: {
                                            if (text === "")
                                                sheet.rejected();
                                            else
                                                text = "";
                                        }
                                    }
                                }

                                Rectangle {
                                    visible: searchInput.text.length > 0
                                    Layout.preferredWidth: 16
                                    Layout.preferredHeight: 16
                                    radius: 8
                                    color: Quiet.selected

                                    ControlIcon {
                                        anchors.centerIn: parent
                                        size: 9
                                        weight: 2.2
                                        color: Quiet.dim
                                        drawing: "M4 4 L12 12 M12 4 L4 12"
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: searchInput.text = ""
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
                            currentIndex: root.sidebarEntries.findIndex(entry => entry.id === root.effectiveSource)
                            ScrollBar.vertical: ScrollBar {
                                policy: ScrollBar.AsNeeded
                                width: 5
                            }

                            Glide {
                                id: pointed

                                z: -1
                                radius: 8
                            }

                            Glide {
                                z: -1
                                row: sidebarList.currentItem
                                radius: 8
                                color: Quiet.accent
                            }

                            delegate: Item {
                                id: sidebarRow

                                required property var modelData
                                readonly property bool selected: root.effectiveSource === modelData.id

                                width: ListView.view.width
                                height: 34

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
                                    onContainsMouseChanged: pointed.hover(sidebarRow, containsMouse)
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
                                    model: sheet.visible && sheet.page === "gallery" ? root.previewItems : []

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
                                            scale: cardMouse.pressed ? 0.98 : cardMouse.containsMouse || plusMouse.containsMouse ? 1.025 : 1

                                            Behavior on scale {
                                                NumberAnimation {
                                                    duration: Motion.ms(160)
                                                    easing.type: Easing.OutCubic
                                                }
                                            }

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
                                                x: -7
                                                y: -7
                                                width: 26
                                                height: 26
                                                radius: 13
                                                color: "#28c840"
                                                scale: plus.value
                                                visible: scale > 0.01

                                                Spring {
                                                    id: plus

                                                    target: cardMouse.containsMouse || plusMouse.containsMouse ? 1 : 0
                                                    damping: 26
                                                    precision: 0.004
                                                }

                                                ControlIcon {
                                                    anchors.centerIn: parent
                                                    size: 14
                                                    weight: 2.2
                                                    color: "#ffffff"
                                                    drawing: "M8 3 V13 M3 8 H13"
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
                                                        color: sizePill.active ? (Quiet.light ? "#ffffff" : "#141416") : Quiet.dim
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

                        ControlIcon {
                            anchors.centerIn: parent
                            size: 11
                            weight: 1.9
                            color: Quiet.dim
                            drawing: "M4 4 L12 12 M12 4 L4 12"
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

        Loader {
            id: clockEditor

            active: sheet.page === "clock" && sheet.clock !== null
            anchors.centerIn: parent
            onLoaded: item.begin(root.customizeClock, root.customizeCity)

            Connections {
                target: root

                function onCustomizeIdChanged(): void {
                    if (root.customizeId)
                        clockEditor.item?.begin(root.customizeClock, root.customizeCity);
                }
            }

            sourceComponent: ClockEditor {
                entry: sheet.clock
                onChanged: patch => root.updateWidget(root.customizeId, patch)
                onClosed: root.customizeId = ""
            }
        }
    }

    component Badge: MouseArea {
        id: badge

        required property string drawing
        property bool shown

        signal triggered

        width: 26
        height: 26
        scale: pop.value * (pressed ? 0.9 : 1)
        visible: pop.value > 0.01
        enabled: shown
        hoverEnabled: true
        onClicked: triggered()

        Spring {
            id: pop

            target: badge.shown ? 1 : 0
            damping: 26
            precision: 0.004
        }

        Rectangle {
            anchors.fill: parent
            radius: 13
            color: Quiet.light ? "#ffffff" : badge.containsMouse ? "#404044" : "#303032"
            border.width: 1
            border.color: Quiet.floatingLine

            ControlIcon {
                anchors.centerIn: parent
                size: 14
                weight: 1.8
                drawing: badge.drawing
            }
        }
    }
}
