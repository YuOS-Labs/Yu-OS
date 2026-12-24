pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia.I18n
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false
    property bool scrubbing: false
    property real targetProgress: 0
    property string searchText: ""
    property int liveActiveWsId: 1
    property string hyprSockPath: ""
    property string hyprSock2Path: ""

    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`

    readonly property var excludedIds: ({
        "com.yuos.launcher": true,
        "yuos-launcher": true,
        "com.yuos.launchpad": true,
        "yuos-launchpad": true,
        "yuos-desktop-reviews": true,
        "gnome-system-monitor-kde": true,
        "org.gnome.systemmonitor": true,
        "org.fcitx.fcitx5-migrator": true,
        "kbd-layout-viewer5": true
    })

    readonly property var priorityOrder: [
        "com.yuos.files",
        "com.yuos.browser",
        "com.yuos.term",
        "com.yuos.store",
        "com.yuos.settings",
        "com.yuos.mail",
        "com.yuos.calendar",
        "com.yuos.edit",
        "com.yuos.player",
        "com.yuos.screenshot",
        "com.yuos.agent",
        "com.yuos.workspace",
        "ai.storyteller.wordcraft",
        "ai.storyteller.gridcraft",
        "ai.storyteller.deckcraft",
        "ai.storyteller.pdfcraft"
    ]

    readonly property var allApps: {
        const entries = DesktopEntries.applications?.values ?? [];
        const _rt = Quiet.runtimeIcons;
        const byCanonical = new Map();

        for (let i = 0; i < entries.length; ++i) {
            const entry = entries[i];
            if (!entry || entry.noDisplay)
                continue;
            const rawId = `${entry.id || ""}`.trim();
            if (!rawId)
                continue;
            const rawLower = rawId.toLowerCase().replace(/\.desktop$/i, "");
            if (excludedIds[rawLower])
                continue;

            const canonical = Quiet.dockId(rawId) || rawId;
            const canonLower = canonical.toLowerCase();
            if (!canonLower || excludedIds[canonLower])
                continue;

            const displayName = `${Quiet.title(canonical) || entry.name || canonical}`.trim();
            const keywords = Array.isArray(entry.keywords) ? entry.keywords.join(" ") : "";
            const cats = Array.isArray(entry.categories) ? entry.categories.join(" ") : "";
            const haystack = `${displayName} ${entry.name || ""} ${entry.genericName || ""} ${rawId} ${canonical} ${keywords} ${cats}`.toLowerCase();

            const item = {
                desktopId: canonical,
                rawId,
                name: displayName,
                icon: Quiet.icon(canonical),
                haystack,
                priority: priorityOrder.indexOf(canonLower)
            };

            const existing = byCanonical.get(canonLower);
            if (!existing || (existing.rawId.toLowerCase() !== canonLower && rawLower === canonLower))
                byCanonical.set(canonLower, item);
        }

        const list = [...byCanonical.values()];
        list.sort((a, b) => {
            const pa = a.priority >= 0 ? a.priority : 9999;
            const pb = b.priority >= 0 ? b.priority : 9999;
            if (pa !== pb)
                return pa - pb;
            return a.name.localeCompare(b.name);
        });
        return list;
    }

    readonly property var filteredApps: {
        const q = searchText.trim().toLowerCase();
        if (!q)
            return allApps;
        const tokens = q.split(/\s+/).filter(t => t.length > 0);
        if (tokens.length === 0)
            return allApps;
        return allApps.filter(app => tokens.every(tok => app.haystack.includes(tok)));
    }

    function discoverHyprSockets(): void {
        if (!hyprSockDiscoverProc.running)
            hyprSockDiscoverProc.running = true;
    }

    function syncOpenFlag(): void {
        openStateFile.setText(active ? "1" : "0");
    }

    function open(): void {
        ShellState.missionControlCloseRequested();
        Quiet.refreshRuntimeIcons();
        searchText = "";
        scrubbing = false;
        active = true;
        targetProgress = 0;
        syncOpenFlag();
        Qt.callLater(() => {
            if (root.active && !root.scrubbing)
                root.targetProgress = 1;
        });
    }

    function close(): void {
        scrubbing = false;
        active = false;
        targetProgress = 0;
        syncOpenFlag();
    }

    function toggle(): void {
        if (active)
            close();
        else
            open();
    }

    function scrub(p: real): void {
        const clamped = Math.max(0, Math.min(1, p));
        if (!scrubbing && !active && clamped > 0) {
            ShellState.missionControlCloseRequested();
            Quiet.refreshRuntimeIcons();
            searchText = "";
        }
        scrubbing = true;
        targetProgress = clamped;
    }

    function settle(shouldOpen: bool): void {
        scrubbing = false;
        if (shouldOpen) {
            active = true;
            if (targetProgress < 0.05) {
                targetProgress = 0;
                Qt.callLater(() => {
                    if (root.active && !root.scrubbing)
                        root.targetProgress = 1;
                });
            } else {
                targetProgress = 1;
            }
        } else {
            active = false;
            targetProgress = 0;
        }
        syncOpenFlag();
    }

    function launchApp(desktopId: string): void {
        if (!desktopId)
            return;
        close();
        Qt.callLater(() => Quiet.activate(desktopId));
    }

    function handleGesturePayload(raw: string): void {
        const msg = (raw || "").trim();
        if (msg.startsWith("scrub:")) {
            const v = parseFloat(msg.slice(6));
            if (!isNaN(v))
                scrub(v);
        } else if (msg === "settle:1") {
            settle(true);
        } else if (msg === "settle:0") {
            settle(false);
        } else if (msg === "toggle") {
            toggle();
        } else if (msg === "open") {
            open();
        } else if (msg === "close") {
            close();
        }
    }

    function handleHyprEvent(line: string): void {
        if (!line)
            return;
        if (line.startsWith("custom>>yuos-lp:")) {
            handleGesturePayload(line.slice("custom>>yuos-lp:".length));
            return;
        }
        const sep = line.indexOf(">>");
        if (sep <= 0)
            return;
        const ev = line.slice(0, sep);
        if (ev === "workspacev2" || ev === "workspace") {
            const wsId = parseInt(line.slice(sep + 2).split(",")[0], 10);
            if (!isNaN(wsId) && wsId >= 1)
                root.liveActiveWsId = wsId;
        }
    }

    Component.onCompleted: {
        syncOpenFlag();
        discoverHyprSockets();
    }

    Connections {
        target: ShellState
        function onLaunchpadToggleRequested(): void {
            root.toggle();
        }
        function onLaunchpadCloseRequested(): void {
            if (root.active || root.scrubbing)
                root.close();
        }
    }

    Timer {
        id: hyprReconnectTimer
        interval: 1000
        onTriggered: root.discoverHyprSockets()
    }

    Process {
        id: hyprSockDiscoverProc

        command: [
            "/usr/bin/python3",
            "-c",
            "import glob,os,socket\n"
            + "rt=os.environ.get('XDG_RUNTIME_DIR') or f'/run/user/{os.getuid()}'\n"
            + "cands=[]\n"
            + "his=os.environ.get('HYPRLAND_INSTANCE_SIGNATURE')\n"
            + "if his:\n"
            + " cands.append(os.path.join(rt,'hypr',his,'.socket.sock'))\n"
            + "for base in (os.path.join(rt,'hypr'),'/tmp/hypr'):\n"
            + " found=glob.glob(os.path.join(base,'*','.socket.sock'))\n"
            + " found.sort(key=lambda p:os.path.getmtime(p),reverse=True)\n"
            + " cands.extend(found)\n"
            + "seen=set()\n"
            + "for p in cands:\n"
            + " if p in seen: continue\n"
            + " seen.add(p)\n"
            + " try:\n"
            + "  s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.settimeout(0.3); s.connect(p); s.close(); print(p); raise SystemExit(0)\n"
            + " except OSError:\n"
            + "  pass\n"
            + "raise SystemExit(1)\n"
        ]
        stdout: StdioCollector { id: hyprSockOut }
        onExited: exitCode => {
            const p = (hyprSockOut.text || "").trim();
            if (exitCode === 0 && p.endsWith("/.socket.sock")) {
                const changed = p !== root.hyprSockPath;
                if (changed && hyprEventsSock.connected)
                    hyprEventsSock.connected = false;
                root.hyprSockPath = p;
                root.hyprSock2Path = p.slice(0, -".socket.sock".length) + ".socket2.sock";
                if (!hyprEventsSock.connected)
                    hyprEventsSock.connected = true;
            } else {
                hyprReconnectTimer.restart();
            }
        }
    }

    Socket {
        id: hyprEventsSock

        path: root.hyprSock2Path
        connected: root.hyprSock2Path !== ""
        parser: SplitParser {
            onRead: line => root.handleHyprEvent(line)
        }
        onConnectedChanged: {
            if (!connected && root.hyprSock2Path !== "")
                hyprReconnectTimer.restart();
        }
        onError: {
            if (!connected)
                hyprReconnectTimer.restart();
        }
    }

    FileView {
        id: openStateFile
        path: `${root.cacheDir}/lp-open`
        printErrors: false
        atomicWrites: false
    }

    FileView {
        id: activeSpaceFile
        path: `${root.cacheDir}/active-space`
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: {
            const n = parseInt((text() || "").trim(), 10);
            if (!isNaN(n) && n >= 1)
                root.liveActiveWsId = n;
        }
    }

    FileView {
        id: gestureFile
        property bool initialized: false
        path: `${root.cacheDir}/lp-gesture`
        printErrors: false
        watchChanges: true
        onFileChanged: {
            initialized = true;
            if (!hyprEventsSock.connected)
                reload();
        }
        onLoaded: {
            if (!initialized) {
                initialized = true;
                return;
            }
            if (!hyprEventsSock.connected)
                root.handleGesturePayload(text());
        }
    }

    IpcHandler {
        target: "launchpad"

        function open(): void {
            root.open();
        }

        function close(): void {
            root.close();
        }

        function toggle(): void {
            root.toggle();
        }

        function isOpen(): bool {
            return root.active;
        }
    }

    Variants {
        model: Screens.screens

        StyledWindow {
            id: overlay

            required property ShellScreen modelData
            property real progress: root.targetProgress
            property bool wheelCooldown: false
            property real swipeSpeed: 0

            readonly property int activeWsId: root.liveActiveWsId > 0 ? root.liveActiveWsId : Hypr.activeWsId
            readonly property int stageW: Math.max(640, (overlay.screen?.width ?? 0) > 0 ? overlay.screen.width : overlay.width)
            readonly property int stageH: Math.max(400, (overlay.screen?.height ?? 0) > 0 ? overlay.screen.height : overlay.height)
            readonly property int cols: stageW >= 1360 ? 7 : (stageW >= 1040 ? 6 : 5)
            readonly property int rows: stageH >= 840 ? 5 : 4
            readonly property int perPage: cols * rows
            readonly property int sidePad: Math.max(48, Math.round(stageW * 0.088))
            readonly property int topBarOffset: Math.max(28, Math.round(stageH * 0.044))
            readonly property int gridTop: topBarOffset + 62
            readonly property int gridBottom: Math.max(58, Math.round(stageH * 0.075))
            readonly property real gridW: Math.max(320, stageW - sidePad * 2)
            readonly property real gridH: Math.max(200, stageH - gridTop - gridBottom)
            readonly property real cellW: gridW / cols
            readonly property real cellH: gridH / rows
            readonly property int iconPx: Math.max(52, Math.min(76, Math.round(Math.min(cellW * 0.56, cellH * 0.54))))

            readonly property var pages: {
                const list = root.filteredApps;
                const chunk = Math.max(1, overlay.perPage);
                const out = [];
                for (let i = 0; i < list.length; i += chunk)
                    out.push(list.slice(i, i + chunk));
                return out.length > 0 ? out : [[]];
            }

            screen: modelData
            name: "yuos-launchpad"
            visible: root.active || root.scrubbing || progress > 0.005
            implicitWidth: modelData.width
            implicitHeight: modelData.height
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: (root.active || root.scrubbing) ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

            Behavior on progress {
                enabled: !root.scrubbing
                NumberAnimation {
                    duration: Motion.ms(260)
                    easing.type: Easing.OutCubic
                }
            }

            Timer {
                id: wheelResetTimer
                interval: 240
                onTriggered: overlay.wheelCooldown = false
            }

            Timer {
                id: swipeEndTimer
                interval: 100
                onTriggered: overlay.swipeSpeed = 0
            }

            function stepPage(delta: int): void {
                if (pages.length <= 1)
                    return;
                const next = Math.max(0, Math.min(pages.length - 1, pager.currentIndex + delta));
                if (next !== pager.currentIndex)
                    pager.currentIndex = next;
            }

            onVisibleChanged: {
                if (visible) {
                    pager.positionViewAtIndex(0, ListView.Beginning);
                    pager.currentIndex = 0;
                    if (root.active)
                        searchInput.forceActiveFocus();
                } else {
                    root.searchText = "";
                }
            }

            Connections {
                target: root
                function onActiveChanged(): void {
                    if (root.active && overlay.visible)
                        searchInput.forceActiveFocus();
                }
                function onSearchTextChanged(): void {
                    if (overlay.visible) {
                        pager.positionViewAtIndex(0, ListView.Beginning);
                        pager.currentIndex = 0;
                    }
                }
            }

            Item {
                id: stageRoot

                anchors.fill: parent

                // Blurred current-desktop wallpaper backdrop (classic macOS Launchpad).
                Item {
                    anchors.fill: parent
                    opacity: overlay.progress
                    scale: 1.05 - 0.05 * overlay.progress

                    Image {
                        id: wallpaperSource

                        anchors.fill: parent
                        source: Wallpapers.urlForWorkspace(overlay.activeWsId)
                        fillMode: Image.PreserveAspectCrop
                        sourceSize: Qt.size(Math.round(overlay.stageW * 0.5), Math.round(overlay.stageH * 0.5))
                        smooth: true
                        cache: true
                        visible: false
                    }

                    MultiEffect {
                        anchors.fill: parent
                        source: wallpaperSource
                        blurEnabled: true
                        blur: 1.0
                        blurMax: 64
                        autoPaddingEnabled: false
                        saturation: 0.12
                    }

                    Rectangle {
                        anchors.fill: parent
                        color: "#0b0f1a"
                        opacity: 0.36
                    }
                }

                // Foreground zoom layer (1.14 -> 1.0 on open, 1.0 -> 1.14 on close).
                Item {
                    id: zoomLayer

                    anchors.fill: parent
                    opacity: overlay.progress
                    scale: 1.14 - 0.14 * overlay.progress

                    // Click empty backdrop to dismiss Launchpad.
                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.close()
                    }

                    // 2-finger trackpad scroll / mouse wheel flips pages smoothly.
                    WheelHandler {
                        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                        onWheel: event => {
                            const dx = event.angleDelta.x;
                            const dy = event.angleDelta.y;
                            const primary = Math.abs(dx) >= Math.abs(dy) ? dx : dy;
                            const speed = Math.abs(primary);
                            // A swipe turns one page. It coasts on ever more slowly, so one that speeds up is another swipe.
                            const touchpad = event.pixelDelta.x !== 0 || event.pixelDelta.y !== 0;
                            const swiped = !touchpad || speed > overlay.swipeSpeed * 1.5;
                            overlay.swipeSpeed = speed;
                            swipeEndTimer.restart();
                            if (overlay.wheelCooldown || !swiped || speed < 18 || overlay.pages.length <= 1)
                                return;
                            overlay.wheelCooldown = true;
                            wheelResetTimer.restart();
                            overlay.stepPage(primary < 0 ? 1 : -1);
                        }
                    }

                    // Classic macOS Launchpad centered search pill.
                    Rectangle {
                        id: searchPill

                        x: Math.round((parent.width - width) / 2)
                        y: overlay.topBarOffset
                        width: Math.min(276, overlay.stageW - 72)
                        height: 36
                        radius: 10
                        color: searchInput.activeFocus ? "#33ffffff" : "#24ffffff"
                        border.width: 1
                        border.color: searchInput.activeFocus ? "#7affffff" : "#40ffffff"
                        z: 20

                        MouseArea {
                            anchors.fill: parent
                            onClicked: searchInput.forceActiveFocus()
                        }

                        // Magnifying glass icon
                        Item {
                            id: searchIcon

                            width: 15
                            height: 15
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: parent.left
                            anchors.leftMargin: 12
                            opacity: 0.85

                            Rectangle {
                                x: 1
                                y: 1
                                width: 10
                                height: 10
                                radius: 5
                                color: "transparent"
                                border.width: 1.6
                                border.color: "#ffffff"
                            }

                            Rectangle {
                                x: 10
                                y: 9.5
                                width: 5.5
                                height: 1.6
                                radius: 0.8
                                color: "#ffffff"
                                rotation: 45
                                transformOrigin: Item.Left
                            }
                        }

                        Text {
                            visible: searchInput.text.length === 0
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: searchIcon.right
                            anchors.leftMargin: 8
                            text: Tr.tr("Search")
                            color: "#b8ffffff"
                            font.pixelSize: 14
                            font.weight: Font.Normal
                            textFormat: Text.PlainText
                        }

                        TextInput {
                            id: searchInput

                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: searchIcon.right
                            anchors.leftMargin: 8
                            anchors.right: clearSearchBtn.visible ? clearSearchBtn.left : parent.right
                            anchors.rightMargin: 8
                            color: "#ffffff"
                            selectionColor: "#88005cfe"
                            selectedTextColor: "#ffffff"
                            font.pixelSize: 14
                            clip: true
                            focus: true
                            text: root.searchText
                            onTextEdited: root.searchText = text

                            Keys.onEscapePressed: {
                                if (root.searchText.length > 0)
                                    root.searchText = "";
                                else
                                    root.close();
                            }

                            Keys.onReturnPressed: {
                                if (root.filteredApps.length > 0)
                                    root.launchApp(root.filteredApps[0].desktopId);
                            }

                            Keys.onEnterPressed: {
                                if (root.filteredApps.length > 0)
                                    root.launchApp(root.filteredApps[0].desktopId);
                            }

                            Keys.onLeftPressed: event => {
                                if (root.searchText.length === 0) {
                                    overlay.stepPage(-1);
                                    event.accepted = true;
                                } else {
                                    event.accepted = false;
                                }
                            }

                            Keys.onRightPressed: event => {
                                if (root.searchText.length === 0) {
                                    overlay.stepPage(1);
                                    event.accepted = true;
                                } else {
                                    event.accepted = false;
                                }
                            }
                        }

                        Rectangle {
                            id: clearSearchBtn

                            visible: root.searchText.length > 0
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.right: parent.right
                            anchors.rightMargin: 9
                            width: 18
                            height: 18
                            radius: 9
                            color: clearSearchMouse.containsMouse ? "#52ffffff" : "#34ffffff"

                            Text {
                                anchors.centerIn: parent
                                text: "\u00d7"
                                color: "#ffffff"
                                font.pixelSize: 12
                                font.weight: Font.Medium
                            }

                            MouseArea {
                                id: clearSearchMouse

                                anchors.fill: parent
                                hoverEnabled: true
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    root.searchText = "";
                                    searchInput.forceActiveFocus();
                                }
                            }
                        }
                    }

                    // Multi-page horizontal Launchpad app grid.
                    ListView {
                        id: pager

                        x: 0
                        y: overlay.gridTop
                        width: parent.width
                        height: overlay.gridH
                        orientation: ListView.Horizontal
                        snapMode: ListView.SnapOneItem
                        highlightRangeMode: ListView.StrictlyEnforceRange
                        highlightMoveDuration: 280
                        boundsBehavior: Flickable.DragAndOvershootBounds
                        interactive: overlay.pages.length > 1
                        clip: true
                        model: overlay.pages

                        delegate: Item {
                            id: pageItem

                            required property var modelData
                            required property int index

                            width: pager.width
                            height: pager.height

                            MouseArea {
                                anchors.fill: parent
                                onClicked: root.close()
                            }

                            Grid {
                                anchors.left: parent.left
                                anchors.leftMargin: overlay.sidePad
                                anchors.top: parent.top
                                columns: overlay.cols
                                width: overlay.gridW

                                Repeater {
                                    model: pageItem.modelData

                                    delegate: Item {
                                        id: appTile

                                        required property var modelData
                                        required property int index

                                        readonly property bool hovered: tileMouse.containsMouse
                                        readonly property bool pressed: tileMouse.pressed
                                        readonly property bool searchPrimary: root.searchText.trim().length > 0 && pageItem.index === 0 && appTile.index === 0

                                        width: overlay.cellW
                                        height: overlay.cellH

                                        Rectangle {
                                            anchors.centerIn: tileContent
                                            width: Math.min(appTile.width - 8, Math.max(overlay.iconPx + 42, 118))
                                            height: overlay.iconPx + 46
                                            radius: 18
                                            color: appTile.pressed
                                                ? "#2cffffff"
                                                : (appTile.hovered || appTile.searchPrimary ? "#1effffff" : "transparent")
                                            border.width: appTile.searchPrimary ? 1 : 0
                                            border.color: "#44ffffff"

                                            Behavior on color {
                                                ColorAnimation {
                                                    duration: Motion.ms(120)
                                                }
                                            }
                                        }

                                        Column {
                                            id: tileContent

                                            anchors.centerIn: parent
                                            spacing: 10
                                            width: appTile.width - 14

                                            Item {
                                                width: overlay.iconPx
                                                height: overlay.iconPx
                                                anchors.horizontalCenter: parent.horizontalCenter
                                                scale: appTile.pressed ? 0.90 : (appTile.hovered ? 1.08 : 1.0)

                                                Behavior on scale {
                                                    NumberAnimation {
                                                        duration: Motion.ms(130)
                                                        easing.type: Easing.OutCubic
                                                    }
                                                }

                                                Image {
                                                    id: appIconImg

                                                    anchors.fill: parent
                                                    source: appTile.modelData.icon
                                                    sourceSize: Qt.size(Math.ceil(overlay.iconPx * 1.5), Math.ceil(overlay.iconPx * 1.5))
                                                    fillMode: Image.PreserveAspectFit
                                                    asynchronous: true
                                                    smooth: true
                                                    visible: status === Image.Ready
                                                }

                                                Rectangle {
                                                    anchors.fill: parent
                                                    anchors.margins: 4
                                                    radius: Math.round(overlay.iconPx * 0.22)
                                                    color: "#38ffffff"
                                                    border.width: 1
                                                    border.color: "#44ffffff"
                                                    visible: appIconImg.status !== Image.Ready

                                                    Text {
                                                        anchors.centerIn: parent
                                                        text: (appTile.modelData.name || "?").slice(0, 1).toUpperCase()
                                                        color: "#ffffff"
                                                        font.pixelSize: Math.round(overlay.iconPx * 0.42)
                                                        font.weight: Font.DemiBold
                                                        textFormat: Text.PlainText
                                                    }
                                                }
                                            }

                                            Item {
                                                width: parent.width
                                                height: 20

                                                Text {
                                                    x: 0
                                                    y: 1
                                                    width: parent.width
                                                    horizontalAlignment: Text.AlignHCenter
                                                    text: appTile.modelData.name
                                                    color: "#88000000"
                                                    font.pixelSize: 13
                                                    font.weight: Font.Medium
                                                    elide: Text.ElideRight
                                                    maximumLineCount: 1
                                                    textFormat: Text.PlainText
                                                }

                                                Text {
                                                    x: 0
                                                    y: 0
                                                    width: parent.width
                                                    horizontalAlignment: Text.AlignHCenter
                                                    text: appTile.modelData.name
                                                    color: "#f8fafc"
                                                    font.pixelSize: 13
                                                    font.weight: Font.Medium
                                                    elide: Text.ElideRight
                                                    maximumLineCount: 1
                                                    textFormat: Text.PlainText
                                                }
                                            }
                                        }

                                        MouseArea {
                                            id: tileMouse

                                            anchors.fill: parent
                                            hoverEnabled: true
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: root.launchApp(appTile.modelData.desktopId)
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Classic bottom page dots.
                    Row {
                        id: pageDots

                        visible: overlay.pages.length > 1
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: Math.max(24, Math.round(overlay.stageH * 0.032))
                        spacing: 10
                        z: 20

                        Repeater {
                            model: overlay.pages.length

                            delegate: Item {
                                id: dotSlot

                                required property int index
                                readonly property bool current: pager.currentIndex === index

                                width: 16
                                height: 16

                                Rectangle {
                                    anchors.centerIn: parent
                                    width: dotSlot.current ? 8 : 7
                                    height: width
                                    radius: width / 2
                                    color: dotSlot.current ? "#ffffff" : (dotMouse.containsMouse ? "#a8ffffff" : "#58ffffff")

                                    Behavior on color {
                                        ColorAnimation {
                                            duration: Motion.ms(140)
                                        }
                                    }
                                }

                                MouseArea {
                                    id: dotMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: pager.currentIndex = dotSlot.index
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
