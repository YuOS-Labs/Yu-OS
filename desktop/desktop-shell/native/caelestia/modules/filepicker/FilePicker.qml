pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property var client: null
    property bool active: false
    property ShellScreen targetScreen: null
    property string requestId: ""
    property string mode: "open"
    property string dialogTitle: ""
    property string acceptLabel: Tr.tr("Select")
    property string currentDir: ""
    property string saveFileName: ""
    property string viewMode: "list"
    property bool showHidden: false
    property string searchQuery: ""
    property string sortBy: "name"
    property bool sortAsc: true
    property var filters: []
    property int activeFilter: 0
    property var places: []
    property var breadcrumbs: []
    property var entries: []
    property var selectedPaths: []
    property int anchorIndex: -1
    property var backStack: []
    property var forwardStack: []
    property int listSeq: 0
    property string errorText: ""
    property bool creatingFolder: false
    property bool filterMenuOpen: false
    property string renamingPath: ""
    property string pendingSelectPath: ""
    property int menuIndex: -1
    readonly property var menuEntry: menuIndex >= 0 && menuIndex < entries.length ? entries[menuIndex] : null

    // The fixed strings yuos-file-portal sends; anything else is already for display.
    readonly property var portalStrings: ({
        "Home": Tr.tr("Home"),
        "Recent": Tr.tr("Recent"),
        "Desktop": Tr.tr("Desktop"),
        "Downloads": Tr.tr("Downloads"),
        "Documents": Tr.tr("Documents"),
        "Pictures": Tr.tr("Pictures"),
        "Videos": Tr.tr("Videos"),
        "Music": Tr.tr("Music"),
        "Wallpapers": Tr.tr("Wallpapers"),
        "All files": Tr.tr("All files"),
        "Open File": Tr.tr("Open File"),
        "Save File": Tr.tr("Save File"),
        "Select Folder": Tr.tr("Select Folder"),
        "Select": Tr.tr("Select"),
        "Save": Tr.tr("Save"),
        "File not found": Tr.tr("File not found"),
        "Invalid name": Tr.tr("Invalid name"),
        "Invalid folder name": Tr.tr("Invalid folder name"),
        "Unsupported operation": Tr.tr("Unsupported operation")
    })

    readonly property bool isSave: mode === "save"
    readonly property bool isFolderMode: mode === "folder" || mode === "save_files"
    readonly property bool isMultiple: mode === "open_multiple"
    readonly property bool canConfirm: {
        if (isSave)
            return saveFileName.trim().length > 0 && currentDir !== "" && currentDir !== "__recent__";
        if (isFolderMode) {
            if (selectedPaths.length > 0)
                return true;
            return currentDir !== "" && currentDir !== "__recent__";
        }
        return selectedPaths.length > 0;
    }
    readonly property var singleSelectedEntry: {
        if (selectedPaths.length !== 1)
            return null;
        const target = selectedPaths[0];
        for (let i = 0; i < entries.length; ++i) {
            if (entries[i].path === target)
                return entries[i];
        }
        return null;
    }

    function fileUrl(path: string): string {
        if (!path)
            return "";
        return "file://" + path.split("/").map(seg => encodeURIComponent(seg)).join("/");
    }

    function iconForKind(kind: string): string {
        switch (kind) {
        case "video": return "movie";
        case "audio": return "music_note";
        case "pdf": return "picture_as_pdf";
        case "archive": return "folder_zip";
        case "code": return "code";
        case "text": return "description";
        case "image": return "image";
        default: return "draft";
        }
    }

    function colorForKind(kind: string): color {
        switch (kind) {
        case "video": return "#9333ea";
        case "audio": return "#db2777";
        case "pdf": return "#dc2626";
        case "archive": return "#d97706";
        case "code": return "#0284c7";
        case "text": return "#2563eb";
        case "image": return "#059669";
        default: return Quiet.dim;
        }
    }

    function sendMsg(obj: var): void {
        if (!client || !client.connected)
            return;
        client.write(JSON.stringify(obj) + "\n");
        client.flush();
    }

    function resetState(): void {
        active = false;
        requestId = "";
        entries = [];
        selectedPaths = [];
        anchorIndex = -1;
        backStack = [];
        forwardStack = [];
        searchQuery = "";
        errorText = "";
        creatingFolder = false;
        filterMenuOpen = false;
        renamingPath = "";
        menuIndex = -1;
    }

    function requestList(dir: string): void {
        listSeq += 1;
        sendMsg({
            type: "list",
            seq: listSeq,
            dir: dir,
            filterIndex: activeFilter,
            showHidden: showHidden,
            query: searchQuery,
            sortBy: sortBy,
            sortAsc: sortAsc
        });
    }

    function navigateTo(dir: string, recordHistory = true): void {
        if (!dir)
            return;
        if (recordHistory && currentDir && dir !== currentDir) {
            backStack = [...backStack, currentDir];
            forwardStack = [];
        }
        currentDir = dir;
        selectedPaths = [];
        anchorIndex = -1;
        errorText = "";
        creatingFolder = false;
        filterMenuOpen = false;
        renamingPath = "";
        requestList(dir);
    }

    function goBack(): void {
        if (backStack.length === 0)
            return;
        const prev = backStack[backStack.length - 1];
        backStack = backStack.slice(0, -1);
        if (currentDir)
            forwardStack = [...forwardStack, currentDir];
        navigateTo(prev, false);
    }

    function goForward(): void {
        if (forwardStack.length === 0)
            return;
        const next = forwardStack[forwardStack.length - 1];
        forwardStack = forwardStack.slice(0, -1);
        if (currentDir)
            backStack = [...backStack, currentDir];
        navigateTo(next, false);
    }

    function goUp(): void {
        if (breadcrumbs.length > 1) {
            navigateTo(breadcrumbs[breadcrumbs.length - 2].path, true);
        } else if (currentDir && currentDir !== "/" && currentDir !== "__recent__") {
            const idx = currentDir.lastIndexOf("/");
            navigateTo(idx > 0 ? currentDir.slice(0, idx) : "/", true);
        }
    }

    function isPathSelected(path: string): bool {
        return selectedPaths.includes(path);
    }

    function selectEntry(idx: int, modifiers: int): void {
        if (idx < 0 || idx >= entries.length)
            return;
        const entry = entries[idx];
        const selectable = isFolderMode ? entry.isDir : !entry.isDir;

        if (isSave && !entry.isDir)
            saveFileName = entry.name;

        if (!selectable) {
            selectedPaths = [];
            anchorIndex = idx;
            return;
        }

        if (isMultiple && (modifiers & Qt.ShiftModifier) && anchorIndex >= 0 && anchorIndex < entries.length) {
            const lo = Math.min(anchorIndex, idx);
            const hi = Math.max(anchorIndex, idx);
            const range = [];
            for (let i = lo; i <= hi; ++i) {
                if (isFolderMode ? entries[i].isDir : !entries[i].isDir)
                    range.push(entries[i].path);
            }
            selectedPaths = range;
            return;
        }

        if (isMultiple && (modifiers & Qt.ControlModifier)) {
            if (selectedPaths.includes(entry.path))
                selectedPaths = selectedPaths.filter(p => p !== entry.path);
            else
                selectedPaths = [...selectedPaths, entry.path];
            anchorIndex = idx;
            return;
        }

        selectedPaths = [entry.path];
        anchorIndex = idx;
    }

    function activateEntry(idx: int): void {
        if (idx < 0 || idx >= entries.length)
            return;
        const entry = entries[idx];
        if (entry.isDir) {
            navigateTo(entry.path, true);
            return;
        }
        if (isSave) {
            saveFileName = entry.name;
            confirmSelection();
        } else if (!isFolderMode) {
            selectedPaths = [entry.path];
            confirmSelection();
        }
    }

    function confirmSelection(): void {
        if (!canConfirm)
            return;
        let paths = [];
        if (isSave) {
            const name = saveFileName.trim();
            if (!name || !currentDir || currentDir === "__recent__")
                return;
            if (name.startsWith("/"))
                paths = [name];
            else
                paths = [currentDir === "/" ? `/${name}` : `${currentDir}/${name}`];
        } else if (isFolderMode) {
            paths = selectedPaths.length > 0 ? selectedPaths : [currentDir];
        } else {
            paths = selectedPaths;
        }
        const id = requestId;
        const fidx = activeFilter;
        sendMsg({ type: "result", id: id, response: 0, paths: paths, filterIndex: fidx });
        resetState();
    }

    function cancelSelection(): void {
        const id = requestId;
        if (id)
            sendMsg({ type: "result", id: id, response: 1, paths: [] });
        resetState();
    }

    function createFolder(name: string): void {
        const clean = name.trim();
        if (!clean)
            return;
        sendMsg({ type: "mkdir", dir: currentDir, name: clean });
    }

    function fileOp(op: string, path: string, name = ""): void {
        if (path)
            sendMsg({ type: "fileop", op: op, path: path, name: name });
    }

    function commitRename(path: string, name: string): void {
        if (renamingPath !== path)
            return;
        renamingPath = "";
        const clean = name.trim();
        if (clean && clean !== path.slice(path.lastIndexOf("/") + 1))
            fileOp("rename", path, clean);
    }

    function setSort(key: string): void {
        sortBy = key;
        sortAsc = key === "name";
        requestList(currentDir);
    }

    function toggleHidden(): void {
        showHidden = !showHidden;
        requestList(currentDir);
    }

    function handleMessage(line: string, conn: var): void {
        if (!line)
            return;
        let msg;
        try {
            msg = JSON.parse(line);
        } catch (_err) {
            return;
        }
        if (msg.type === "open") {
            if (root.client && root.client !== conn)
                root.client.connected = false;
            root.client = conn;
            let focused = null;
            for (const s of Screens.screens) {
                if (!focused)
                    focused = s;
                if (Hypr.monitorFor(s)?.focused) {
                    focused = s;
                    break;
                }
            }
            targetScreen = focused;
            requestId = msg.id ?? "";
            mode = msg.mode ?? "open";
            dialogTitle = msg.title ?? "";
            acceptLabel = msg.acceptLabel ?? Tr.tr("Select");
            currentDir = msg.currentDir ?? "";
            saveFileName = msg.currentName ?? "";
            filters = Array.isArray(msg.filters) ? msg.filters : [];
            activeFilter = typeof msg.activeFilter === "number" ? msg.activeFilter : 0;
            places = Array.isArray(msg.places) ? msg.places : [];
            viewMode = msg.defaultView === "grid" ? "grid" : "list";
            showHidden = Boolean(msg.showHidden);
            searchQuery = "";
            sortBy = "name";
            sortAsc = true;
            breadcrumbs = Array.isArray(msg.breadcrumbs) ? msg.breadcrumbs : [];
            entries = Array.isArray(msg.entries) ? msg.entries : [];
            selectedPaths = [];
            anchorIndex = -1;
            backStack = [];
            forwardStack = [];
            errorText = msg.error ?? "";
            creatingFolder = false;
            filterMenuOpen = false;
            active = true;
        } else if (msg.type === "listing") {
            if (typeof msg.seq === "number" && msg.seq < listSeq)
                return;
            currentDir = msg.dir ?? currentDir;
            breadcrumbs = Array.isArray(msg.breadcrumbs) ? msg.breadcrumbs : breadcrumbs;
            entries = Array.isArray(msg.entries) ? msg.entries : [];
            errorText = msg.error ?? "";
            const valid = new Set(entries.map(e => e.path));
            selectedPaths = selectedPaths.filter(p => valid.has(p));
            if (pendingSelectPath) {
                const idx = entries.findIndex(e => e.path === pendingSelectPath);
                pendingSelectPath = "";
                if (idx >= 0)
                    selectEntry(idx, 0);
            }
        } else if (msg.type === "fileop_done") {
            if (msg.error) {
                errorText = msg.error;
            } else if (msg.op !== "reveal") {
                errorText = "";
                if (msg.op !== "trash")
                    pendingSelectPath = msg.path ?? "";
                requestList(currentDir);
            }
        } else if (msg.type === "mkdir_done") {
            if (msg.error) {
                errorText = msg.error;
            } else {
                creatingFolder = false;
                errorText = "";
                if (msg.path)
                    navigateTo(msg.path, true);
                else
                    requestList(currentDir);
            }
        } else if (msg.type === "cancel") {
            if (!msg.id || msg.id === requestId)
                resetState();
        }
    }

    Timer {
        id: searchDebounce
        interval: 110
        onTriggered: {
            if (root.active)
                root.requestList(root.currentDir);
        }
    }

    SocketServer {
        id: server

        active: true
        path: `${Quickshell.env("XDG_RUNTIME_DIR") || "/tmp"}/yuos-file-picker.sock`
        handler: Socket {
            id: conn

            onConnectedChanged: {
                if (!connected && root.client === conn) {
                    root.client = null;
                    root.resetState();
                }
            }

            parser: SplitParser {
                onRead: line => root.handleMessage(line, conn)
            }
        }
    }

    Variants {
        model: root.active && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property color cardBg: Quiet.light ? "#fcfdff" : "#141925"
            readonly property color sidebarBg: Quiet.light ? "#f2f5fb" : "#0e121c"
            readonly property color subtleBg: Quiet.light ? "#eef3fa" : Qt.rgba(1, 1, 1, 0.06)
            readonly property color hoverBg: Quiet.light ? Qt.alpha("#005cfe", 0.06) : Qt.rgba(1, 1, 1, 0.07)
            readonly property color selectedBg: Quiet.light ? Qt.alpha("#005cfe", 0.11) : Qt.alpha("#005cfe", 0.26)
            readonly property color selectedStroke: Quiet.light ? "#005cfe" : "#4b8eff"
            readonly property color dividerColor: Quiet.light ? Qt.alpha("#0f2042", 0.09) : Qt.rgba(1, 1, 1, 0.08)
            readonly property color outerBorder: Quiet.light ? Qt.alpha("#0f2042", 0.14) : Qt.rgba(1, 1, 1, 0.14)
            readonly property color textPrimary: Quiet.light ? "#151c28" : "#eef2f8"
            readonly property color textSecondary: Quiet.light ? "#5b667a" : "#97a3b8"
            readonly property color accentText: Quiet.light ? "#005cfe" : "#6ea8ff"
            readonly property real fontScale: GlobalConfig.appearance.font.scale

            property real cardX: Math.round((width - card.width) / 2)
            property real cardY: Math.round((height - card.height) / 2)
            property bool dragged: false
            property real reveal: 0

            screen: modelData
            name: "yuos-file-picker"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

            Component.onCompleted: {
                reveal = 1;
                if (root.isSave) {
                    saveInput.forceActiveFocus();
                    const dot = saveInput.text.lastIndexOf(".");
                    if (dot > 0)
                        saveInput.select(0, dot);
                    else
                        saveInput.selectAll();
                } else {
                    keyScope.forceActiveFocus();
                }
            }

            Behavior on reveal {
                NumberAnimation {
                    duration: Motion.ms(140)
                    easing.type: Easing.OutCubic
                }
            }

            // Dimmed backdrop scrim
            Rectangle {
                anchors.fill: parent
                color: Quiet.light ? Qt.alpha("#0a1222", 0.22 * overlay.reveal) : Qt.rgba(0, 0, 0, 0.48 * overlay.reveal)

                MouseArea {
                    anchors.fill: parent
                    onClicked: root.filterMenuOpen = false
                }
            }

            Item {
                id: keyScope
                anchors.fill: parent
                focus: true

                function beginCreatingFolder(): void {
                    if (!root.currentDir || root.currentDir === "__recent__")
                        return;
                    root.filterMenuOpen = false;
                    root.creatingFolder = true;
                    root.errorText = "";
                    newFolderInput.text = "";
                    newFolderInput.forceActiveFocus();
                }

                Keys.onEscapePressed: {
                    if (root.filterMenuOpen) {
                        root.filterMenuOpen = false;
                    } else if (root.creatingFolder) {
                        root.creatingFolder = false;
                        root.errorText = "";
                    } else if (root.searchQuery !== "") {
                        root.searchQuery = "";
                        searchInput.text = "";
                        root.requestList(root.currentDir);
                    } else {
                        root.cancelSelection();
                    }
                }

                Keys.onPressed: event => {
                    if ((event.modifiers & Qt.ControlModifier) && (event.modifiers & Qt.ShiftModifier) && event.key === Qt.Key_N) {
                        beginCreatingFolder();
                        event.accepted = true;
                        return;
                    }
                    if ((event.modifiers & Qt.ControlModifier) && (event.key === Qt.Key_F || event.key === Qt.Key_L)) {
                        searchInput.forceActiveFocus();
                        searchInput.selectAll();
                        event.accepted = true;
                        return;
                    }
                    if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_H) {
                        root.showHidden = !root.showHidden;
                        root.requestList(root.currentDir);
                        event.accepted = true;
                        return;
                    }
                    if ((event.modifiers & Qt.ControlModifier) && (event.modifiers & Qt.ShiftModifier) && (event.key === Qt.Key_Period || event.key === Qt.Key_Greater)) {
                        root.toggleHidden();
                        event.accepted = true;
                        return;
                    }
                    if (searchInput.activeFocus || saveInput.activeFocus || newFolderInput.activeFocus || root.renamingPath)
                        return;

                    const focused = root.anchorIndex >= 0 && root.anchorIndex < root.entries.length ? root.entries[root.anchorIndex] : null;
                    if (focused && (event.modifiers & Qt.ControlModifier) && (event.key === Qt.Key_Backspace || event.key === Qt.Key_Delete)) {
                        root.fileOp("trash", focused.path);
                        event.accepted = true;
                    } else if (focused && (event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_D) {
                        root.fileOp("duplicate", focused.path);
                        event.accepted = true;
                    } else if (focused && (event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_R) {
                        root.fileOp("reveal", focused.path);
                        event.accepted = true;
                    } else if (event.key === Qt.Key_Backspace) {
                        root.goUp();
                        event.accepted = true;
                    } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        if (root.anchorIndex >= 0 && root.anchorIndex < root.entries.length && root.entries[root.anchorIndex].isDir && !root.isFolderMode) {
                            root.navigateTo(root.entries[root.anchorIndex].path, true);
                        } else if (root.canConfirm) {
                            root.confirmSelection();
                        }
                        event.accepted = true;
                    } else if (event.key === Qt.Key_Down || event.key === Qt.Key_Up) {
                        if (root.entries.length === 0)
                            return;
                        const delta = event.key === Qt.Key_Down ? 1 : -1;
                        const next = Math.max(0, Math.min(root.entries.length - 1, root.anchorIndex + delta));
                        root.selectEntry(next, event.modifiers);
                        if (root.viewMode === "list")
                            listView.positionViewAtIndex(next, ListView.Contain);
                        else
                            gridView.positionViewAtIndex(next, GridView.Contain);
                        event.accepted = true;
                    }
                }

                Item {
                    id: card

                    width: Math.min(900, Math.max(580, overlay.width - 72))
                    height: Math.min(580, Math.max(380, overlay.height - 96))
                    x: overlay.dragged
                        ? Math.max(12, Math.min(overlay.width - width - 12, overlay.cardX))
                        : Math.round((overlay.width - width) / 2)
                    y: overlay.dragged
                        ? Math.max(12, Math.min(overlay.height - height - 12, overlay.cardY))
                        : Math.round((overlay.height - height) / 2)
                    opacity: overlay.reveal
                    scale: 0.97 + 0.03 * overlay.reveal

                    RectangularShadow {
                        anchors.fill: cardFrame
                        radius: cardFrame.radius
                        blur: 36
                        spread: -4
                        offset.y: 12
                        color: Quiet.light ? Qt.alpha("#0a1630", 0.20) : Qt.rgba(0, 0, 0, 0.58)
                    }

                    ClippingRectangle {
                        id: cardFrame

                        anchors.fill: parent
                        radius: 14
                        color: overlay.cardBg
                        border.width: 1
                        border.color: overlay.outerBorder

                        RowLayout {
                            anchors.fill: parent
                            spacing: 0

                            // Left sidebar
                            Rectangle {
                                id: sidebar

                                Layout.preferredWidth: 210
                                Layout.fillHeight: true
                                color: overlay.sidebarBg

                                ColumnLayout {
                                    anchors.fill: parent
                                    spacing: 0

                                    // Draggable title header
                                    Item {
                                        Layout.fillWidth: true
                                        Layout.preferredHeight: 52

                                        MouseArea {
                                            anchors.fill: parent
                                            property real pressX: 0
                                            property real pressY: 0
                                            onPressed: mouse => {
                                                if (!overlay.dragged) {
                                                    overlay.cardX = card.x;
                                                    overlay.cardY = card.y;
                                                    overlay.dragged = true;
                                                }
                                                pressX = mouse.x;
                                                pressY = mouse.y;
                                            }
                                            onPositionChanged: mouse => {
                                                if (pressed) {
                                                    overlay.cardX += mouse.x - pressX;
                                                    overlay.cardY += mouse.y - pressY;
                                                }
                                            }
                                        }

                                        Text {
                                            anchors.left: parent.left
                                            anchors.right: parent.right
                                            anchors.verticalCenter: parent.verticalCenter
                                            anchors.leftMargin: 16
                                            anchors.rightMargin: 10
                                            text: root.portalStrings[root.dialogTitle] ?? root.dialogTitle
                                            color: overlay.textPrimary
                                            font.pixelSize: Math.round(13.5 * overlay.fontScale)
                                            font.weight: Font.DemiBold
                                            elide: Text.ElideRight
                                            textFormat: Text.PlainText
                                        }
                                    }

                                    Flickable {
                                        Layout.fillWidth: true
                                        Layout.fillHeight: true
                                        contentWidth: width
                                        contentHeight: placesCol.implicitHeight + 12
                                        clip: true
                                        boundsBehavior: Flickable.StopAtBounds

                                        Column {
                                            id: placesCol

                                            x: 8
                                            y: 2
                                            width: parent.width - 16
                                            spacing: 2

                                            Repeater {
                                                model: root.places

                                                delegate: Rectangle {
                                                    id: placeRow

                                                    required property var modelData
                                                    readonly property bool isActive: root.currentDir === modelData.path

                                                    width: placesCol.width
                                                    height: 34
                                                    radius: 8
                                                    color: isActive ? overlay.selectedBg : (placeMouse.containsMouse ? overlay.hoverBg : "transparent")

                                                    RowLayout {
                                                        anchors.fill: parent
                                                        anchors.leftMargin: 10
                                                        anchors.rightMargin: 10
                                                        spacing: 9

                                                        MaterialIcon {
                                                            text: placeRow.modelData.icon ?? "folder"
                                                            color: placeRow.isActive ? overlay.accentText : overlay.textSecondary
                                                            fill: placeRow.isActive ? 1 : 0
                                                            fontStyle: Tokens.font.icon.size(13).build()
                                                        }

                                                        Text {
                                                            Layout.fillWidth: true
                                                            text: root.portalStrings[placeRow.modelData.label] ?? placeRow.modelData.label ?? ""
                                                            color: placeRow.isActive ? overlay.accentText : overlay.textPrimary
                                                            font.pixelSize: Math.round(13 * overlay.fontScale)
                                                            font.weight: placeRow.isActive ? Font.Medium : Font.Normal
                                                            elide: Text.ElideRight
                                                            textFormat: Text.PlainText
                                                        }
                                                    }

                                                    MouseArea {
                                                        id: placeMouse
                                                        anchors.fill: parent
                                                        hoverEnabled: true
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: root.navigateTo(placeRow.modelData.path, true)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Sidebar vertical hairline
                            Rectangle {
                                Layout.preferredWidth: 1
                                Layout.fillHeight: true
                                color: overlay.dividerColor
                            }

                            // Main right column
                            ColumnLayout {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                spacing: 0

                                // Top navigation & controls bar
                                Item {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 52

                                    MouseArea {
                                        anchors.fill: parent
                                        property real pressX: 0
                                        property real pressY: 0
                                        onPressed: mouse => {
                                            if (!overlay.dragged) {
                                                overlay.cardX = card.x;
                                                overlay.cardY = card.y;
                                                overlay.dragged = true;
                                            }
                                            pressX = mouse.x;
                                            pressY = mouse.y;
                                        }
                                        onPositionChanged: mouse => {
                                            if (pressed) {
                                                overlay.cardX += mouse.x - pressX;
                                                overlay.cardY += mouse.y - pressY;
                                            }
                                        }
                                    }

                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.leftMargin: 12
                                        anchors.rightMargin: 12
                                        spacing: 6

                                        // Back / Forward
                                        ToolbarIconBtn {
                                            iconName: "arrow_back"
                                            enabled: root.backStack.length > 0
                                            onClicked: root.goBack()
                                        }

                                        ToolbarIconBtn {
                                            iconName: "arrow_forward"
                                            enabled: root.forwardStack.length > 0
                                            onClicked: root.goForward()
                                        }

                                        // Breadcrumbs
                                        Flickable {
                                            id: crumbFlick

                                            Layout.fillWidth: true
                                            Layout.preferredHeight: 30
                                            contentWidth: crumbRow.implicitWidth
                                            contentHeight: height
                                            clip: true
                                            boundsBehavior: Flickable.StopAtBounds
                                            onContentWidthChanged: {
                                                if (contentWidth > width)
                                                    contentX = contentWidth - width;
                                                else
                                                    contentX = 0;
                                            }

                                            Row {
                                                id: crumbRow
                                                anchors.verticalCenter: parent.verticalCenter
                                                spacing: 2

                                                Repeater {
                                                    model: root.breadcrumbs

                                                    delegate: Row {
                                                        id: crumbDelegate

                                                        required property var modelData
                                                        required property int index
                                                        readonly property bool isLast: index === root.breadcrumbs.length - 1

                                                        spacing: 2

                                                        MaterialIcon {
                                                            visible: crumbDelegate.index > 0
                                                            anchors.verticalCenter: parent.verticalCenter
                                                            text: "chevron_right"
                                                            color: overlay.textSecondary
                                                            opacity: 0.55
                                                            fontStyle: Tokens.font.icon.size(11).build()
                                                        }

                                                        Rectangle {
                                                            anchors.verticalCenter: parent.verticalCenter
                                                            width: Math.min(140, crumbText.implicitWidth + 14)
                                                            height: 26
                                                            radius: 6
                                                            color: !crumbDelegate.isLast && crumbMouse.containsMouse ? overlay.hoverBg : "transparent"

                                                            Text {
                                                                id: crumbText
                                                                anchors.centerIn: parent
                                                                width: Math.min(implicitWidth, parent.width - 14)
                                                                text: (crumbDelegate.index === 0 ? root.portalStrings[crumbDelegate.modelData.label] : undefined) ?? crumbDelegate.modelData.label ?? ""
                                                                color: crumbDelegate.isLast ? overlay.textPrimary : overlay.textSecondary
                                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                                font.weight: crumbDelegate.isLast ? Font.DemiBold : Font.Normal
                                                                elide: Text.ElideMiddle
                                                                textFormat: Text.PlainText
                                                            }

                                                            MouseArea {
                                                                id: crumbMouse
                                                                anchors.fill: parent
                                                                hoverEnabled: !crumbDelegate.isLast
                                                                cursorShape: crumbDelegate.isLast ? Qt.ArrowCursor : Qt.PointingHandCursor
                                                                onClicked: {
                                                                    if (!crumbDelegate.isLast)
                                                                        root.navigateTo(crumbDelegate.modelData.path, true);
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Search pill
                                        Rectangle {
                                            Layout.preferredWidth: 164
                                            Layout.preferredHeight: 30
                                            radius: 15
                                            color: overlay.subtleBg
                                            border.width: 1
                                            border.color: searchInput.activeFocus ? "#005cfe" : overlay.dividerColor

                                            RowLayout {
                                                anchors.fill: parent
                                                anchors.leftMargin: 9
                                                anchors.rightMargin: 7
                                                spacing: 5

                                                MaterialIcon {
                                                    text: "search"
                                                    color: overlay.textSecondary
                                                    fontStyle: Tokens.font.icon.size(12).build()
                                                }

                                                TextInput {
                                                    id: searchInput

                                                    Layout.fillWidth: true
                                                    color: overlay.textPrimary
                                                    selectionColor: "#005cfe"
                                                    selectedTextColor: "#ffffff"
                                                    font.pixelSize: Math.round(12 * overlay.fontScale)
                                                    clip: true
                                                    verticalAlignment: TextInput.AlignVCenter
                                                    onTextChanged: {
                                                        if (root.searchQuery !== text) {
                                                            root.searchQuery = text;
                                                            searchDebounce.restart();
                                                        }
                                                    }
                                                    Keys.onEscapePressed: {
                                                        text = "";
                                                        keyScope.forceActiveFocus();
                                                    }

                                                    Text {
                                                        anchors.fill: parent
                                                        verticalAlignment: Text.AlignVCenter
                                                        text: Tr.tr("Search")
                                                        color: overlay.textSecondary
                                                        opacity: 0.65
                                                        font: searchInput.font
                                                        visible: searchInput.text.length === 0
                                                        textFormat: Text.PlainText
                                                    }
                                                }

                                                MaterialIcon {
                                                    visible: searchInput.text.length > 0
                                                    text: "close"
                                                    color: overlay.textSecondary
                                                    fontStyle: Tokens.font.icon.size(11).build()

                                                    MouseArea {
                                                        anchors.fill: parent
                                                        anchors.margins: -4
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: {
                                                            searchInput.text = "";
                                                            keyScope.forceActiveFocus();
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // View mode segmented toggle
                                        Rectangle {
                                            Layout.preferredWidth: 60
                                            Layout.preferredHeight: 30
                                            radius: 8
                                            color: overlay.subtleBg
                                            border.width: 1
                                            border.color: overlay.dividerColor

                                            Row {
                                                anchors.centerIn: parent
                                                spacing: 2

                                                Rectangle {
                                                    width: 26
                                                    height: 24
                                                    radius: 6
                                                    color: root.viewMode === "grid" ? overlay.selectedBg : (gridBtnMouse.containsMouse ? overlay.hoverBg : "transparent")
                                                    MaterialIcon {
                                                        anchors.centerIn: parent
                                                        text: "grid_view"
                                                        color: root.viewMode === "grid" ? overlay.accentText : overlay.textSecondary
                                                        fontStyle: Tokens.font.icon.size(12).build()
                                                    }
                                                    MouseArea {
                                                        id: gridBtnMouse
                                                        anchors.fill: parent
                                                        hoverEnabled: true
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: root.viewMode = "grid"
                                                    }
                                                }

                                                Rectangle {
                                                    width: 26
                                                    height: 24
                                                    radius: 6
                                                    color: root.viewMode === "list" ? overlay.selectedBg : (listBtnMouse.containsMouse ? overlay.hoverBg : "transparent")
                                                    MaterialIcon {
                                                        anchors.centerIn: parent
                                                        text: "view_list"
                                                        color: root.viewMode === "list" ? overlay.accentText : overlay.textSecondary
                                                        fontStyle: Tokens.font.icon.size(12).build()
                                                    }
                                                    MouseArea {
                                                        id: listBtnMouse
                                                        anchors.fill: parent
                                                        hoverEnabled: true
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: root.viewMode = "list"
                                                    }
                                                }
                                            }
                                        }

                                        // New folder
                                        ToolbarIconBtn {
                                            visible: root.currentDir !== "__recent__"
                                            iconName: "create_new_folder"
                                            activeState: root.creatingFolder
                                            onClicked: {
                                                if (root.creatingFolder)
                                                    root.creatingFolder = false;
                                                else
                                                    keyScope.beginCreatingFolder();
                                            }
                                        }

                                        // Hidden files toggle
                                        ToolbarIconBtn {
                                            visible: root.currentDir !== "__recent__"
                                            iconName: root.showHidden ? "visibility" : "visibility_off"
                                            activeState: root.showHidden
                                            onClicked: {
                                                root.showHidden = !root.showHidden;
                                                root.requestList(root.currentDir);
                                            }
                                        }

                                        // Close button
                                        Rectangle {
                                            Layout.preferredWidth: 28
                                            Layout.preferredHeight: 28
                                            radius: 7
                                            color: closeMouse.pressed
                                                ? Qt.rgba(0.95, 0.25, 0.25, 0.22)
                                                : (closeMouse.containsMouse ? Qt.rgba(0.95, 0.25, 0.25, 0.12) : "transparent")

                                            MaterialIcon {
                                                anchors.centerIn: parent
                                                text: "close"
                                                color: closeMouse.containsMouse ? "#ef4444" : overlay.textSecondary
                                                fontStyle: Tokens.font.icon.size(13).build()
                                            }

                                            MouseArea {
                                                id: closeMouse
                                                anchors.fill: parent
                                                hoverEnabled: true
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: root.cancelSelection()
                                            }
                                        }
                                    }
                                }

                                // Top hairline
                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 1
                                    color: overlay.dividerColor
                                }

                                // Inline New Folder strip
                                Rectangle {
                                    visible: root.creatingFolder
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 44
                                    color: overlay.subtleBg

                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.leftMargin: 14
                                        anchors.rightMargin: 14
                                        spacing: 8

                                        MaterialIcon {
                                            text: "create_new_folder"
                                            color: overlay.accentText
                                            fontStyle: Tokens.font.icon.size(14).build()
                                        }

                                        Rectangle {
                                            Layout.fillWidth: true
                                            Layout.preferredHeight: 30
                                            radius: 8
                                            color: overlay.cardBg
                                            border.width: 1
                                            border.color: newFolderInput.activeFocus ? "#005cfe" : overlay.dividerColor

                                            TextInput {
                                                id: newFolderInput

                                                anchors.fill: parent
                                                anchors.leftMargin: 10
                                                anchors.rightMargin: 10
                                                color: overlay.textPrimary
                                                selectionColor: "#005cfe"
                                                selectedTextColor: "#ffffff"
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                verticalAlignment: TextInput.AlignVCenter
                                                clip: true
                                                Keys.onReturnPressed: root.createFolder(text)
                                                Keys.onEnterPressed: root.createFolder(text)
                                                Keys.onEscapePressed: {
                                                    root.creatingFolder = false;
                                                    keyScope.forceActiveFocus();
                                                }

                                                Text {
                                                    anchors.fill: parent
                                                    verticalAlignment: Text.AlignVCenter
                                                    text: Tr.tr("Folder name")
                                                    color: overlay.textSecondary
                                                    opacity: 0.65
                                                    font: newFolderInput.font
                                                    visible: newFolderInput.text.length === 0
                                                    textFormat: Text.PlainText
                                                }
                                            }
                                        }

                                        Rectangle {
                                            Layout.preferredWidth: createLabel.implicitWidth + 20
                                            Layout.preferredHeight: 30
                                            radius: 8
                                            color: newFolderInput.text.trim().length > 0 ? "#005cfe" : overlay.selectedBg
                                            opacity: newFolderInput.text.trim().length > 0 ? 1 : 0.5

                                            Text {
                                                id: createLabel
                                                anchors.centerIn: parent
                                                text: Tr.tr("Create")
                                                color: newFolderInput.text.trim().length > 0 ? "#ffffff" : overlay.textSecondary
                                                font.pixelSize: Math.round(12 * overlay.fontScale)
                                                font.weight: Font.Medium
                                                textFormat: Text.PlainText
                                            }

                                            MouseArea {
                                                anchors.fill: parent
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: root.createFolder(newFolderInput.text)
                                            }
                                        }
                                    }

                                    Rectangle {
                                        anchors.left: parent.left
                                        anchors.right: parent.right
                                        anchors.bottom: parent.bottom
                                        height: 1
                                        color: overlay.dividerColor
                                    }
                                }

                                // Error banner (only shown on actual error)
                                Rectangle {
                                    visible: root.errorText !== ""
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 32
                                    color: Qt.rgba(0.95, 0.25, 0.25, 0.12)

                                    Text {
                                        anchors.left: parent.left
                                        anchors.right: parent.right
                                        anchors.verticalCenter: parent.verticalCenter
                                        anchors.leftMargin: 14
                                        anchors.rightMargin: 14
                                        text: root.portalStrings[root.errorText] ?? root.errorText.replace(/^“(.*)” already exists$/, (match, name) => Tr.tr("“%1” already exists").arg(name))
                                        color: "#ef4444"
                                        font.pixelSize: Math.round(12 * overlay.fontScale)
                                        elide: Text.ElideRight
                                        textFormat: Text.PlainText
                                    }
                                }

                                // File browser content + optional right image preview
                                RowLayout {
                                    Layout.fillWidth: true
                                    Layout.fillHeight: true
                                    spacing: 0

                                    Item {
                                        id: browserContent
                                        Layout.fillWidth: true
                                        Layout.fillHeight: true

                                        TapHandler {
                                            acceptedButtons: Qt.RightButton
                                            onTapped: eventPoint => {
                                                root.filterMenuOpen = false;
                                                root.selectedPaths = [];
                                                root.menuIndex = -1;
                                                folderMenu.popup(eventPoint.position.x, eventPoint.position.y);
                                            }
                                        }

                                        function openItemMenu(idx: int, source: Item, x: real, y: real): void {
                                            keyScope.forceActiveFocus();
                                            root.filterMenuOpen = false;
                                            if (!root.isPathSelected(root.entries[idx].path))
                                                root.selectEntry(idx, 0);
                                            root.menuIndex = idx;
                                            const p = source.mapToItem(browserContent, x, y);
                                            itemMenu.popup(p.x, p.y);
                                        }

                                        PickerMenu {
                                            id: folderMenu

                                            parent: browserContent
                                            hasChecks: true

                                            Action {
                                                text: Tr.tr("New Folder")
                                                enabled: root.currentDir !== "" && root.currentDir !== "__recent__"
                                                onTriggered: keyScope.beginCreatingFolder()
                                            }

                                            PickerMenuSeparator {}

                                            PickerMenu {
                                                title: Tr.tr("Sort By")
                                                hasChecks: true

                                                Action {
                                                    text: Tr.tr("Name")
                                                    checkable: true
                                                    checked: root.sortBy === "name"
                                                    onTriggered: root.setSort("name")
                                                }
                                                Action {
                                                    text: Tr.tr("Date Modified")
                                                    checkable: true
                                                    checked: root.sortBy === "mtime"
                                                    onTriggered: root.setSort("mtime")
                                                }
                                                Action {
                                                    text: Tr.tr("Size")
                                                    checkable: true
                                                    checked: root.sortBy === "size"
                                                    onTriggered: root.setSort("size")
                                                }
                                            }

                                            Action {
                                                text: Tr.tr("Show Hidden Files")
                                                checkable: true
                                                checked: root.showHidden
                                                onTriggered: root.toggleHidden()
                                            }
                                        }

                                        PickerMenu {
                                            id: itemMenu

                                            parent: browserContent

                                            Action {
                                                text: Tr.tr("Open")
                                                enabled: root.menuEntry !== null && (root.menuEntry.isDir || (!root.isSave && !root.isFolderMode))
                                                onTriggered: root.activateEntry(root.menuIndex)
                                            }

                                            PickerMenuSeparator {}

                                            Action {
                                                text: Tr.tr("Move to Trash")
                                                onTriggered: root.fileOp("trash", root.menuEntry?.path ?? "")
                                            }

                                            PickerMenuSeparator {}

                                            Action {
                                                text: Tr.tr("Rename")
                                                onTriggered: root.renamingPath = root.menuEntry?.path ?? ""
                                            }
                                            Action {
                                                text: Tr.tr("Duplicate")
                                                onTriggered: root.fileOp("duplicate", root.menuEntry?.path ?? "")
                                            }

                                            PickerMenuSeparator {}

                                            Action {
                                                text: Tr.tr("Show in Files")
                                                onTriggered: root.fileOp("reveal", root.menuEntry?.path ?? "")
                                            }
                                        }

                                        Component {
                                            id: renameEditor

                                            Rectangle {
                                                readonly property string editPath: parent ? parent.editPath : ""
                                                readonly property string editName: parent ? parent.editName : ""

                                                radius: 4
                                                color: overlay.cardBg
                                                border.width: 1.5
                                                border.color: "#005cfe"

                                                TextInput {
                                                    anchors.fill: parent
                                                    anchors.leftMargin: 5
                                                    anchors.rightMargin: 5
                                                    text: parent.editName
                                                    color: overlay.textPrimary
                                                    selectionColor: "#005cfe"
                                                    selectedTextColor: "#ffffff"
                                                    font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                                    horizontalAlignment: parent.parent && parent.parent.centered ? TextInput.AlignHCenter : TextInput.AlignLeft
                                                    verticalAlignment: TextInput.AlignVCenter
                                                    clip: true
                                                    Component.onCompleted: {
                                                        forceActiveFocus();
                                                        const dot = text.lastIndexOf(".");
                                                        select(0, dot > 0 ? dot : text.length);
                                                    }
                                                    Keys.onReturnPressed: keyScope.forceActiveFocus()
                                                    Keys.onEnterPressed: keyScope.forceActiveFocus()
                                                    Keys.onEscapePressed: {
                                                        root.renamingPath = "";
                                                        keyScope.forceActiveFocus();
                                                    }
                                                    onActiveFocusChanged: {
                                                        if (!activeFocus)
                                                            root.commitRename(parent.editPath, text);
                                                    }
                                                }
                                            }
                                        }

                                        // Empty state
                                        Column {
                                            visible: root.entries.length === 0
                                            anchors.centerIn: parent
                                            spacing: 8

                                            MaterialIcon {
                                                anchors.horizontalCenter: parent.horizontalCenter
                                                text: root.searchQuery ? "search_off" : "folder_open"
                                                color: overlay.textSecondary
                                                opacity: 0.45
                                                fontStyle: Tokens.font.icon.size(28).build()
                                            }

                                            Text {
                                                anchors.horizontalCenter: parent.horizontalCenter
                                                text: root.searchQuery ? Tr.tr("No matches") : Tr.tr("Empty folder")
                                                color: overlay.textSecondary
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                textFormat: Text.PlainText
                                            }
                                        }

                                        // Grid View (images & visual browsing)
                                        GridView {
                                            id: gridView

                                            visible: root.viewMode === "grid" && root.entries.length > 0
                                            anchors.fill: parent
                                            anchors.leftMargin: 14
                                            anchors.rightMargin: 10
                                            anchors.topMargin: 12
                                            anchors.bottomMargin: 8
                                            clip: true
                                            boundsBehavior: Flickable.StopAtBounds
                                            cellWidth: {
                                                const cols = Math.max(3, Math.floor(width / 156));
                                                return Math.floor(width / cols);
                                            }
                                            cellHeight: 148
                                            model: root.viewMode === "grid" ? root.entries : []

                                            ScrollBar.vertical: ScrollBar {
                                                policy: ScrollBar.AsNeeded
                                            }

                                            delegate: Item {
                                                id: gridTile

                                                required property var modelData
                                                required property int index
                                                readonly property bool selected: root.isPathSelected(modelData.path)

                                                width: gridView.cellWidth
                                                height: gridView.cellHeight

                                                Rectangle {
                                                    anchors.fill: parent
                                                    anchors.margins: 4
                                                    radius: 10
                                                    color: gridTile.selected
                                                        ? overlay.selectedBg
                                                        : (tileMouse.containsMouse ? overlay.hoverBg : "transparent")
                                                    border.width: gridTile.selected ? 1.5 : 0
                                                    border.color: overlay.selectedStroke

                                                    Column {
                                                        anchors.fill: parent
                                                        anchors.margins: 6
                                                        spacing: 6

                                                        // Thumbnail / icon container
                                                        ClippingRectangle {
                                                            width: parent.width
                                                            height: 92
                                                            radius: 8
                                                            border.width: gridTile.modelData.isImage ? 1 : 0
                                                            border.color: overlay.dividerColor
                                                            color: gridTile.modelData.isImage
                                                                ? (Quiet.light ? "#e8eef7" : "#1c2333")
                                                                : "transparent"

                                                            Image {
                                                                visible: gridTile.modelData.isImage
                                                                anchors.fill: parent
                                                                source: gridTile.modelData.isImage ? root.fileUrl(gridTile.modelData.path) : ""
                                                                sourceSize: Qt.size(280, 184)
                                                                fillMode: Image.PreserveAspectCrop
                                                                asynchronous: true
                                                                cache: true
                                                                smooth: true
                                                            }

                                                            Image {
                                                                visible: gridTile.modelData.isDir
                                                                anchors.centerIn: parent
                                                                width: 52
                                                                height: 52
                                                                source: gridTile.modelData.isDir ? Quickshell.shellPath("assets/dock/files.svg") : ""
                                                                sourceSize: Qt.size(64, 64)
                                                                fillMode: Image.PreserveAspectFit
                                                                asynchronous: true
                                                            }

                                                            Rectangle {
                                                                visible: !gridTile.modelData.isDir && !gridTile.modelData.isImage
                                                                anchors.centerIn: parent
                                                                width: 54
                                                                height: 60
                                                                radius: 10
                                                                color: overlay.subtleBg
                                                                border.width: 1
                                                                border.color: overlay.dividerColor

                                                                MaterialIcon {
                                                                    anchors.centerIn: parent
                                                                    anchors.verticalCenterOffset: gridTile.modelData.ext ? -7 : 0
                                                                    text: root.iconForKind(gridTile.modelData.kind)
                                                                    color: root.colorForKind(gridTile.modelData.kind)
                                                                    fontStyle: Tokens.font.icon.size(20).build()
                                                                }

                                                                Text {
                                                                    visible: Boolean(gridTile.modelData.ext)
                                                                    anchors.horizontalCenter: parent.horizontalCenter
                                                                    anchors.bottom: parent.bottom
                                                                    anchors.bottomMargin: 6
                                                                    text: (gridTile.modelData.ext || "").toUpperCase().slice(0, 5)
                                                                    color: overlay.textSecondary
                                                                    font.pixelSize: 11
                                                                    font.weight: Font.Bold
                                                                    textFormat: Text.PlainText
                                                                }
                                                            }
                                                        }

                                                        Loader {
                                                            property string editPath: gridTile.modelData.path
                                                            property string editName: gridTile.modelData.name ?? ""
                                                            property bool centered: true

                                                            visible: active
                                                            active: root.renamingPath === gridTile.modelData.path
                                                            width: parent.width
                                                            height: 24
                                                            sourceComponent: renameEditor
                                                        }

                                                        Text {
                                                            visible: root.renamingPath !== gridTile.modelData.path
                                                            width: parent.width
                                                            height: 30
                                                            text: gridTile.modelData.name ?? ""
                                                            color: gridTile.selected ? overlay.accentText : overlay.textPrimary
                                                            font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                                            font.weight: gridTile.selected ? Font.Medium : Font.Normal
                                                            horizontalAlignment: Text.AlignHCenter
                                                            verticalAlignment: Text.AlignTop
                                                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                                            maximumLineCount: 2
                                                            elide: Text.ElideRight
                                                            lineHeight: 1.15
                                                            textFormat: Text.PlainText
                                                        }
                                                    }

                                                    MouseArea {
                                                        id: tileMouse
                                                        anchors.fill: parent
                                                        enabled: root.renamingPath !== gridTile.modelData.path
                                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                                        hoverEnabled: true
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: mouse => {
                                                            if (mouse.button === Qt.RightButton) {
                                                                browserContent.openItemMenu(gridTile.index, tileMouse, mouse.x, mouse.y);
                                                                return;
                                                            }
                                                            keyScope.forceActiveFocus();
                                                            root.selectEntry(gridTile.index, mouse.modifiers);
                                                        }
                                                        onDoubleClicked: mouse => {
                                                            if (mouse.button === Qt.LeftButton)
                                                                root.activateEntry(gridTile.index);
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // List View
                                        ListView {
                                            id: listView

                                            visible: root.viewMode === "list" && root.entries.length > 0
                                            anchors.fill: parent
                                            anchors.leftMargin: 10
                                            anchors.rightMargin: 10
                                            anchors.topMargin: 8
                                            anchors.bottomMargin: 8
                                            spacing: 2
                                            clip: true
                                            boundsBehavior: Flickable.StopAtBounds
                                            model: root.viewMode === "list" ? root.entries : []

                                            ScrollBar.vertical: ScrollBar {
                                                policy: ScrollBar.AsNeeded
                                            }

                                            delegate: Rectangle {
                                                id: listRow

                                                required property var modelData
                                                required property int index
                                                readonly property bool selected: root.isPathSelected(modelData.path)

                                                width: listView.width - 6
                                                height: 36
                                                radius: 8
                                                color: selected
                                                    ? overlay.selectedBg
                                                    : (rowMouse.containsMouse ? overlay.hoverBg : "transparent")
                                                border.width: selected ? 1 : 0
                                                border.color: selected ? Qt.alpha(overlay.selectedStroke, 0.45) : "transparent"

                                                RowLayout {
                                                    anchors.fill: parent
                                                    anchors.leftMargin: 10
                                                    anchors.rightMargin: 12
                                                    spacing: 10

                                                    Item {
                                                        Layout.preferredWidth: 24
                                                        Layout.preferredHeight: 24

                                                        ClippingRectangle {
                                                            visible: listRow.modelData.isImage
                                                            anchors.fill: parent
                                                            radius: 5
                                                            color: Quiet.light ? "#e8eef7" : "#1c2333"

                                                            Image {
                                                                anchors.fill: parent
                                                                source: listRow.modelData.isImage ? root.fileUrl(listRow.modelData.path) : ""
                                                                sourceSize: Qt.size(48, 48)
                                                                fillMode: Image.PreserveAspectCrop
                                                                asynchronous: true
                                                                cache: true
                                                            }
                                                        }

                                                        Image {
                                                            visible: listRow.modelData.isDir
                                                            anchors.centerIn: parent
                                                            width: 21
                                                            height: 21
                                                            source: listRow.modelData.isDir ? Quickshell.shellPath("assets/dock/files.svg") : ""
                                                            sourceSize: Qt.size(32, 32)
                                                            fillMode: Image.PreserveAspectFit
                                                        }

                                                        MaterialIcon {
                                                            visible: !listRow.modelData.isDir && !listRow.modelData.isImage
                                                            anchors.centerIn: parent
                                                            text: root.iconForKind(listRow.modelData.kind)
                                                            color: root.colorForKind(listRow.modelData.kind)
                                                            fontStyle: Tokens.font.icon.size(14).build()
                                                        }
                                                    }

                                                    Loader {
                                                        property string editPath: listRow.modelData.path
                                                        property string editName: listRow.modelData.name ?? ""
                                                        property bool centered: false

                                                        visible: active
                                                        active: root.renamingPath === listRow.modelData.path
                                                        Layout.fillWidth: true
                                                        Layout.preferredHeight: 24
                                                        sourceComponent: renameEditor
                                                    }

                                                    Text {
                                                        visible: root.renamingPath !== listRow.modelData.path
                                                        Layout.fillWidth: true
                                                        text: listRow.modelData.name ?? ""
                                                        color: listRow.selected ? overlay.accentText : overlay.textPrimary
                                                        font.pixelSize: Math.round(13 * overlay.fontScale)
                                                        font.weight: listRow.selected ? Font.Medium : Font.Normal
                                                        elide: Text.ElideRight
                                                        textFormat: Text.PlainText
                                                    }

                                                    Text {
                                                        visible: !listRow.modelData.isDir && Boolean(listRow.modelData.sizeText)
                                                        Layout.preferredWidth: 64
                                                        horizontalAlignment: Text.AlignRight
                                                        text: listRow.modelData.sizeText ?? ""
                                                        color: overlay.textSecondary
                                                        font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                                        textFormat: Text.PlainText
                                                    }

                                                    Text {
                                                        visible: Boolean(listRow.modelData.mtimeText)
                                                        Layout.preferredWidth: 88
                                                        horizontalAlignment: Text.AlignRight
                                                        text: listRow.modelData.mtimeText ?? ""
                                                        color: overlay.textSecondary
                                                        font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                                        textFormat: Text.PlainText
                                                    }
                                                }

                                                MouseArea {
                                                    id: rowMouse
                                                    anchors.fill: parent
                                                    enabled: root.renamingPath !== listRow.modelData.path
                                                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                                                    hoverEnabled: true
                                                    cursorShape: Qt.PointingHandCursor
                                                    onClicked: mouse => {
                                                        if (mouse.button === Qt.RightButton) {
                                                            browserContent.openItemMenu(listRow.index, rowMouse, mouse.x, mouse.y);
                                                            return;
                                                        }
                                                        keyScope.forceActiveFocus();
                                                        root.selectEntry(listRow.index, mouse.modifiers);
                                                    }
                                                    onDoubleClicked: mouse => {
                                                        if (mouse.button === Qt.LeftButton)
                                                            root.activateEntry(listRow.index);
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Right preview pane (shown in list mode when a single image is selected)
                                    Rectangle {
                                        visible: root.viewMode === "list" && root.singleSelectedEntry !== null && root.singleSelectedEntry.isImage
                                        Layout.preferredWidth: 1
                                        Layout.fillHeight: true
                                        color: overlay.dividerColor
                                    }

                                    Item {
                                        visible: root.viewMode === "list" && root.singleSelectedEntry !== null && root.singleSelectedEntry.isImage
                                        Layout.preferredWidth: 224
                                        Layout.fillHeight: true

                                        ColumnLayout {
                                            anchors.fill: parent
                                            anchors.margins: 14
                                            spacing: 10

                                            ClippingRectangle {
                                                Layout.fillWidth: true
                                                Layout.preferredHeight: 156
                                                radius: 10
                                                color: Quiet.light ? "#eef3fa" : "#1c2333"

                                                Image {
                                                    id: previewImg
                                                    anchors.fill: parent
                                                    source: (root.singleSelectedEntry && root.singleSelectedEntry.isImage)
                                                        ? root.fileUrl(root.singleSelectedEntry.path) : ""
                                                    fillMode: Image.PreserveAspectFit
                                                    asynchronous: true
                                                    cache: false
                                                    smooth: true
                                                }
                                            }

                                            Text {
                                                Layout.fillWidth: true
                                                text: root.singleSelectedEntry?.name ?? ""
                                                color: overlay.textPrimary
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                font.weight: Font.DemiBold
                                                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                                maximumLineCount: 2
                                                elide: Text.ElideRight
                                                textFormat: Text.PlainText
                                            }

                                            Text {
                                                Layout.fillWidth: true
                                                text: {
                                                    const parts = [];
                                                    if (previewImg.implicitWidth > 0 && previewImg.implicitHeight > 0)
                                                        parts.push(`${previewImg.implicitWidth} \u00d7 ${previewImg.implicitHeight}`);
                                                    if (root.singleSelectedEntry?.sizeText)
                                                        parts.push(root.singleSelectedEntry.sizeText);
                                                    return parts.join(" \u00b7 ");
                                                }
                                                color: overlay.textSecondary
                                                font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                                textFormat: Text.PlainText
                                            }

                                            Text {
                                                visible: Boolean(root.singleSelectedEntry?.mtimeText)
                                                Layout.fillWidth: true
                                                text: root.singleSelectedEntry?.mtimeText ?? ""
                                                color: overlay.textSecondary
                                                font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                                textFormat: Text.PlainText
                                            }

                                            Item { Layout.fillHeight: true }
                                        }
                                    }
                                }

                                // Bottom hairline
                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 1
                                    color: overlay.dividerColor
                                }

                                // Bottom action bar
                                Item {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: 56

                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.leftMargin: 14
                                        anchors.rightMargin: 14
                                        spacing: 10

                                        // Save filename input
                                        Rectangle {
                                            visible: root.isSave
                                            Layout.fillWidth: true
                                            Layout.preferredHeight: 34
                                            radius: 9
                                            color: overlay.subtleBg
                                            border.width: 1
                                            border.color: saveInput.activeFocus ? "#005cfe" : overlay.dividerColor

                                            TextInput {
                                                id: saveInput

                                                anchors.fill: parent
                                                anchors.leftMargin: 12
                                                anchors.rightMargin: 12
                                                text: root.saveFileName
                                                color: overlay.textPrimary
                                                selectionColor: "#005cfe"
                                                selectedTextColor: "#ffffff"
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                verticalAlignment: TextInput.AlignVCenter
                                                clip: true
                                                onTextChanged: root.saveFileName = text
                                                Keys.onReturnPressed: root.confirmSelection()
                                                Keys.onEnterPressed: root.confirmSelection()
                                                Keys.onEscapePressed: root.cancelSelection()

                                                Text {
                                                    anchors.fill: parent
                                                    verticalAlignment: Text.AlignVCenter
                                                    text: Tr.tr("File name")
                                                    color: overlay.textSecondary
                                                    opacity: 0.65
                                                    font: saveInput.font
                                                    visible: saveInput.text.length === 0
                                                    textFormat: Text.PlainText
                                                }
                                            }
                                        }

                                        // Filter pill (shown only when portal provides filters)
                                        Rectangle {
                                            id: filterPill

                                            visible: root.filters.length > 0
                                            Layout.preferredWidth: Math.min(180, filterPillRow.implicitWidth + 20)
                                            Layout.preferredHeight: 34
                                            radius: 9
                                            color: filterPillMouse.containsMouse ? overlay.hoverBg : overlay.subtleBg
                                            border.width: 1
                                            border.color: root.filterMenuOpen ? "#005cfe" : overlay.dividerColor

                                            RowLayout {
                                                id: filterPillRow
                                                anchors.centerIn: parent
                                                width: Math.min(implicitWidth, parent.width - 16)
                                                spacing: 4

                                                Text {
                                                    Layout.fillWidth: true
                                                    text: root.portalStrings[root.filters[root.activeFilter]?.label ?? "All files"] ?? root.filters[root.activeFilter].label
                                                    color: overlay.textPrimary
                                                    font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                                    elide: Text.ElideRight
                                                    textFormat: Text.PlainText
                                                }

                                                MaterialIcon {
                                                    visible: root.filters.length > 1
                                                    text: root.filterMenuOpen ? "expand_less" : "expand_more"
                                                    color: overlay.textSecondary
                                                    fontStyle: Tokens.font.icon.size(12).build()
                                                }
                                            }

                                            MouseArea {
                                                id: filterPillMouse
                                                anchors.fill: parent
                                                enabled: root.filters.length > 1
                                                hoverEnabled: enabled
                                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                                onClicked: root.filterMenuOpen = !root.filterMenuOpen
                                            }
                                        }

                                        // Selection summary (open/folder mode)
                                        Text {
                                            visible: !root.isSave
                                            Layout.fillWidth: true
                                            text: {
                                                if (root.selectedPaths.length > 1)
                                                    return Tr.tr("%1 items selected").arg(root.selectedPaths.length);
                                                if (root.selectedPaths.length === 1) {
                                                    const p = root.selectedPaths[0];
                                                    return p.slice(p.lastIndexOf("/") + 1);
                                                }
                                                return "";
                                            }
                                            color: overlay.textSecondary
                                            font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                            elide: Text.ElideMiddle
                                            textFormat: Text.PlainText
                                        }

                                        // Cancel button
                                        Rectangle {
                                            Layout.preferredWidth: Math.max(78, cancelBtnText.implicitWidth + 28)
                                            Layout.preferredHeight: 34
                                            radius: 9
                                            color: cancelBtnMouse.pressed
                                                ? overlay.selectedBg
                                                : (cancelBtnMouse.containsMouse ? overlay.hoverBg : overlay.subtleBg)
                                            border.width: 1
                                            border.color: overlay.dividerColor

                                            Text {
                                                id: cancelBtnText
                                                anchors.centerIn: parent
                                                text: Tr.tr("Cancel")
                                                color: overlay.textPrimary
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                font.weight: Font.Medium
                                                textFormat: Text.PlainText
                                            }

                                            MouseArea {
                                                id: cancelBtnMouse
                                                anchors.fill: parent
                                                hoverEnabled: true
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: root.cancelSelection()
                                            }
                                        }

                                        // Primary confirm button
                                        Rectangle {
                                            Layout.preferredWidth: Math.max(88, confirmBtnText.implicitWidth + 30)
                                            Layout.preferredHeight: 34
                                            radius: 9
                                            color: !root.canConfirm
                                                ? "#005cfe"
                                                : (confirmBtnMouse.pressed ? "#004bd6" : (confirmBtnMouse.containsMouse ? "#1a6eff" : "#005cfe"))
                                            opacity: root.canConfirm ? 1.0 : 0.42

                                            Text {
                                                id: confirmBtnText
                                                anchors.centerIn: parent
                                                text: root.portalStrings[root.acceptLabel] ?? root.acceptLabel
                                                color: "#ffffff"
                                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                                font.weight: Font.DemiBold
                                                textFormat: Text.PlainText
                                            }

                                            MouseArea {
                                                id: confirmBtnMouse
                                                anchors.fill: parent
                                                enabled: root.canConfirm
                                                hoverEnabled: true
                                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                                onClicked: root.confirmSelection()
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Filter dropdown popup (floats above card bottom-left)
                    Rectangle {
                        visible: root.filterMenuOpen && root.filters.length > 1
                        x: sidebar.width + 15
                        y: card.height - 62 - height
                        width: 210
                        height: filterMenuCol.implicitHeight + 8
                        radius: 10
                        color: overlay.cardBg
                        border.width: 1
                        border.color: overlay.outerBorder
                        z: 20

                        RectangularShadow {
                            anchors.fill: parent
                            radius: parent.radius
                            blur: 20
                            offset.y: 6
                            color: Quiet.light ? Qt.rgba(0, 0, 0, 0.16) : Qt.rgba(0, 0, 0, 0.48)
                            z: -1
                        }

                        Column {
                            id: filterMenuCol
                            x: 4
                            y: 4
                            width: parent.width - 8
                            spacing: 2

                            Repeater {
                                model: root.filters

                                delegate: Rectangle {
                                    id: fItem

                                    required property var modelData
                                    required property int index
                                    readonly property bool isCurrent: index === root.activeFilter

                                    width: filterMenuCol.width
                                    height: 30
                                    radius: 6
                                    color: isCurrent ? overlay.selectedBg : (fMouse.containsMouse ? overlay.hoverBg : "transparent")

                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.leftMargin: 10
                                        anchors.rightMargin: 10
                                        spacing: 6

                                        Text {
                                            Layout.fillWidth: true
                                            text: root.portalStrings[fItem.modelData.label] ?? fItem.modelData.label ?? ""
                                            color: fItem.isCurrent ? overlay.accentText : overlay.textPrimary
                                            font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                            font.weight: fItem.isCurrent ? Font.Medium : Font.Normal
                                            elide: Text.ElideRight
                                            textFormat: Text.PlainText
                                        }

                                        MaterialIcon {
                                            visible: fItem.isCurrent
                                            text: "check"
                                            color: overlay.accentText
                                            fontStyle: Tokens.font.icon.size(12).build()
                                        }
                                    }

                                    MouseArea {
                                        id: fMouse
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: {
                                            root.activeFilter = fItem.index;
                                            root.filterMenuOpen = false;
                                            root.requestList(root.currentDir);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            component ToolbarIconBtn: Rectangle {
                id: btn

                required property string iconName
                property bool activeState: false
                signal clicked()

                Layout.preferredWidth: 28
                Layout.preferredHeight: 28
                radius: 7
                opacity: enabled ? 1.0 : 0.35
                color: activeState
                    ? overlay.selectedBg
                    : (btnMouse.pressed ? overlay.selectedBg : (btnMouse.containsMouse ? overlay.hoverBg : "transparent"))

                MaterialIcon {
                    anchors.centerIn: parent
                    text: btn.iconName
                    color: btn.activeState ? overlay.accentText : overlay.textSecondary
                    fontStyle: Tokens.font.icon.size(13).build()
                }

                MouseArea {
                    id: btnMouse
                    anchors.fill: parent
                    enabled: btn.enabled
                    hoverEnabled: enabled
                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                    onClicked: btn.clicked()
                }
            }
        }
    }
}
