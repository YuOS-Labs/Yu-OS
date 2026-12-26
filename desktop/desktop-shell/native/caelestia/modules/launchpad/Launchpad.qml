pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false
    property bool scrubbing: false
    property real targetProgress: 0
    property string searchText: ""
    // The App that was picked; its icon flies on while the others fade.
    property string picked: ""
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
        "org.gnome.evince": true,
        "org.gnome.dejadup": true,
        "recoll-searchgui": true,
        "org.gnome.eog": true,
        "org.gnome.fileroller": true,
        "org.gnome.calculator": true,
        "org.gnome.diskutility": true,
        "gnome-disk-image-mounter": true,
        "gnome-disk-image-writer": true,
        "org.gnome.logs": true,
        "org.gnome.baobab": true,
        "org.gnome.seahorse.application": true,
        "org.gnome.font-viewer": true,
        "org.gnome.characters": true,
        "org.gnome.cheese": true,
        "com.github.hluk.copyq": true,
        "simple-scan": true,
        "system-config-printer": true,
        "org.fcitx.fcitx5": true,
        "fcitx5-configtool": true,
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

    readonly property var installedApps: {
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

    // The desktop ids as they are placed, one a line.
    property string order: orderFile.text()

    // Apps keep their places, and new ones come last, as on macOS.
    readonly property var allApps: {
        const ids = order.split("\n");
        const placed = ids.map(id => installedApps.find(app => app.desktopId === id)).filter(app => app);
        return [...placed, ...installedApps.filter(app => !ids.includes(app.desktopId))];
    }

    onAllAppsChanged: Qt.callLater(saveOrder)

    // An app that is gone keeps its place: updating one can take it away for a moment.
    function saveOrder(): void {
        const ids = order.split("\n").filter(id => id);
        order = [...ids, ...allApps.map(app => app.desktopId).filter(id => !ids.includes(id))].join("\n");
        orderFile.setText(order);
    }

    function moveApp(desktopId: string, index: int): void {
        const next = allApps.filter(app => app.desktopId !== desktopId)[index];
        const ids = order.split("\n").filter(id => id !== desktopId);
        ids.splice(next ? ids.indexOf(next.desktopId) : ids.length, 0, desktopId);
        order = ids.join("\n");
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
        picked = "";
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
            picked = "";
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
        picked = desktopId;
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
        id: orderFile

        path: `${Quickshell.env("YUOS_DATA_DIR")}/launchpad-order`
        blockLoading: true
        printErrors: false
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

    component AppIcon: Item {
        id: appIcon

        property var app

        Image {
            id: appIconImg

            anchors.fill: parent
            source: appIcon.app?.icon ?? ""
            sourceSize: Qt.size(Math.ceil(appIcon.width * 1.5), Math.ceil(appIcon.width * 1.5))
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            smooth: true
            visible: status === Image.Ready
        }

        Rectangle {
            anchors.fill: parent
            anchors.margins: 4
            radius: Math.round(appIcon.width * 0.22)
            color: "#38ffffff"
            border.width: 1
            border.color: "#44ffffff"
            visible: appIconImg.status !== Image.Ready

            Text {
                anchors.centerIn: parent
                text: (appIcon.app?.name || "?").slice(0, 1).toUpperCase()
                color: "#ffffff"
                font.pixelSize: Math.round(appIcon.width * 0.42)
                font.weight: Font.DemiBold
                textFormat: Text.PlainText
            }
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
            // The App that is being moved to another place.
            property var held: null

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
                id: turning

                enabled: !root.scrubbing
                NumberAnimation {
                    duration: Motion.ms(turning.targetValue > 0 ? 520 : 240)
                    easing.type: Easing.OutCubic
                }
            }

            // How far the icon at this place has come: those in the middle surface first.
            function surfaced(column: int, row: int): real {
                const away = Math.hypot((column - (cols - 1) / 2) / cols, (row - (rows - 1) / 2) / rows) / 0.71;
                return Math.max(0, Math.min(1, (progress - away * 0.5) / 0.5));
            }

            // Where the icon at this place is drawn, above its name.
            function iconAt(index: int): point {
                const place = index % perPage;
                return Qt.point(sidePad + (place % cols + 0.5) * cellW - iconPx / 2,
                    gridTop + (Math.floor(place / cols) + 0.5) * cellH - iconPx / 2 - 15);
            }

            function pickUp(app: var): void {
                const at = iconAt(root.allApps.findIndex(other => other.desktopId === app.desktopId));
                landing.stop();
                lifted.x = at.x;
                lifted.y = at.y;
                lifted.grip = Qt.point(at.x - finger.point.position.x, at.y - finger.point.position.y);
                held = app;
                lifted.scale = 1.15;
            }

            // The others make room where the held icon is.
            function carry(): void {
                if (!held || !finger.active)
                    return;
                const at = finger.point.position;
                lifted.x = at.x + lifted.grip.x;
                lifted.y = at.y + lifted.grip.y;
                const column = Math.max(0, Math.min(cols - 1, Math.floor((at.x - sidePad) / cellW)));
                const row = Math.max(0, Math.min(rows - 1, Math.floor((at.y - gridTop) / cellH)));
                const index = Math.min(root.allApps.length - 1, pager.currentIndex * perPage + row * cols + column);
                if (root.allApps[index].desktopId !== held.desktopId)
                    root.moveApp(held.desktopId, index);
            }

            function putDown(): void {
                if (!held)
                    return;
                landing.to = iconAt(root.allApps.findIndex(app => app.desktopId === held.desktopId));
                lifted.scale = 1;
                landing.restart();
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
                    held = null;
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

                // Opening, the icons surface one after another; closing, all of it moves on past
                // the viewer, unless an App was picked, which goes alone.
                Item {
                    id: zoomLayer

                    readonly property bool leaving: !root.active && !root.scrubbing

                    anchors.fill: parent
                    opacity: leaving ? overlay.progress : Math.min(1, overlay.progress * 2)
                    scale: leaving && root.picked === "" ? 1.1 - 0.1 * overlay.progress : 1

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

                        ControlIcon {
                            id: searchIcon

                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: parent.left
                            anchors.leftMargin: 12
                            color: "#d9ffffff"
                            drawing: "M7 2.5 A4.5 4.5 0 1 1 6.99 2.5 M10.4 10.4 L13.6 13.6"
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

                            ControlIcon {
                                anchors.centerIn: parent
                                size: 9
                                weight: 2.4
                                color: "#ffffff"
                                drawing: "M4 4 L12 12 M12 4 L4 12"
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
                        highlightMoveDuration: Motion.ms(380)
                        boundsBehavior: Flickable.DragAndOvershootBounds
                        interactive: overlay.pages.length > 1 && !overlay.held
                        clip: true
                        model: overlay.pages.length
                        onCurrentIndexChanged: overlay.carry()

                        delegate: Item {
                            id: pageItem

                            required property int index

                            width: pager.width
                            height: pager.height

                            MouseArea {
                                anchors.fill: parent
                                onClicked: root.close()
                            }

                            Glide {
                                id: pointed

                                radius: 18
                                color: "#1fffffff"
                            }

                            Grid {
                                anchors.left: parent.left
                                anchors.leftMargin: overlay.sidePad
                                anchors.top: parent.top
                                columns: overlay.cols
                                width: overlay.gridW
                                move: Transition {
                                    NumberAnimation {
                                        properties: "x,y"
                                        duration: Motion.ms(260)
                                        easing.type: Easing.OutCubic
                                    }
                                }

                                Repeater {
                                    // Icons that stay while searching move to their new places.
                                    model: ScriptModel {
                                        values: overlay.pages[pageItem.index] ?? []
                                    }

                                    delegate: Item {
                                        id: appTile

                                        required property var modelData
                                        required property int index

                                        readonly property bool pressed: tileMouse.pressed
                                        readonly property bool searchPrimary: root.searchText.trim().length > 0 && pageItem.index === 0 && appTile.index === 0
                                        readonly property bool going: zoomLayer.leaving && root.picked === modelData.desktopId
                                        readonly property real come: zoomLayer.leaving ? 1
                                            : overlay.surfaced(index % overlay.cols, Math.floor(index / overlay.cols))

                                        // The highlight takes its place once the icon has its size.
                                        readonly property bool pointedAt: tileMouse.containsMouse && come === 1 && !overlay.held

                                        onPointedAtChanged: pointed.hover(card, pointedAt)
                                        width: overlay.cellW
                                        height: overlay.cellH
                                        z: going ? 1 : 0
                                        opacity: overlay.held?.desktopId === modelData.desktopId ? 0 : come
                                        scale: 0.55 + 0.45 * come

                                        Item {
                                            id: card

                                            anchors.centerIn: parent
                                            width: Math.min(appTile.width - 8, Math.max(overlay.iconPx + 42, 118))
                                            height: overlay.iconPx + 46
                                        }

                                        // The one that Return opens.
                                        Rectangle {
                                            anchors.fill: card
                                            visible: appTile.searchPrimary
                                            radius: 18
                                            color: "#1fffffff"
                                            border.width: 1
                                            border.color: "#44ffffff"
                                        }

                                        Column {
                                            id: tileContent

                                            anchors.centerIn: parent
                                            spacing: 10
                                            width: appTile.width - 14

                                            AppIcon {
                                                app: appTile.modelData
                                                width: overlay.iconPx
                                                height: overlay.iconPx
                                                anchors.horizontalCenter: parent.horizontalCenter
                                                scale: appTile.going ? 1 + 0.7 * (1 - overlay.progress) : appTile.pressed ? 0.9 : 1

                                                Behavior on scale {
                                                    enabled: !appTile.going
                                                    NumberAnimation {
                                                        duration: Motion.ms(130)
                                                        easing.type: Easing.OutCubic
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
                                            pressAndHoldInterval: 350
                                            onClicked: root.launchApp(appTile.modelData.desktopId)
                                            onPressAndHold: mouse => {
                                                if (root.searchText === "")
                                                    overlay.pickUp(appTile.modelData);
                                                else
                                                    mouse.accepted = false;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // The dot of the page in view is long, and grows and shrinks with the swipe.
                    Row {
                        visible: overlay.pages.length > 1
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: Math.max(24, Math.round(overlay.stageH * 0.032))
                        z: 20

                        Repeater {
                            model: overlay.pages.length

                            delegate: Item {
                                id: dotSlot

                                required property int index
                                readonly property real near: Math.max(0, 1 - Math.abs(pager.contentX / Math.max(1, pager.width) - index))

                                width: 18 + 13 * near
                                height: 16

                                Rectangle {
                                    anchors.centerIn: parent
                                    width: 7 + 13 * dotSlot.near
                                    height: 7
                                    radius: 3.5
                                    color: Qt.rgba(1, 1, 1, Math.max(dotMouse.containsMouse ? 0.66 : 0.35, dotSlot.near))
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

                    AppIcon {
                        id: lifted

                        // From the pointer to its corner.
                        property point grip

                        app: overlay.held
                        visible: !!overlay.held
                        width: overlay.iconPx
                        height: overlay.iconPx
                        z: 30

                        Behavior on scale {
                            NumberAnimation {
                                duration: Motion.ms(130)
                                easing.type: Easing.OutCubic
                            }
                        }

                        ParallelAnimation {
                            id: landing

                            property point to

                            onFinished: overlay.held = null

                            NumberAnimation {
                                target: lifted
                                property: "x"
                                to: landing.to.x
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }

                            NumberAnimation {
                                target: lifted
                                property: "y"
                                to: landing.to.y
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }
                        }
                    }

                    // On top of everything, as the icon it follows leaves its page when that is turned.
                    Item {
                        anchors.fill: parent
                        z: 30

                        PointHandler {
                            id: finger

                            readonly property int edge: !active || !overlay.held ? 0
                                : point.position.x < overlay.sidePad / 2 ? -1
                                : point.position.x > overlay.stageW - overlay.sidePad / 2 ? 1 : 0

                            onPointChanged: overlay.carry()
                            onActiveChanged: {
                                if (!active)
                                    overlay.putDown();
                            }
                        }

                        Timer {
                            interval: 700
                            repeat: true
                            running: finger.edge !== 0
                            onTriggered: overlay.stepPage(finger.edge)
                        }
                    }
                }
            }
        }
    }
}
