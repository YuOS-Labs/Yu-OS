pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false
    property bool scrubbing: false
    property real targetProgress: 0
    property string selectedKey: ""
    property var savedSpaces: [1]
    property int liveActiveWsId: 1
    property var liveMonitors: []
    property var liveWorkspaces: []
    property var liveClients: []
    property int hyprRev: 0
    property bool hyprQueryPending: false

    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`
    readonly property string wallpaperUrl: {
        const raw = `${Wallpapers.current || Wallpapers.systemWallpaper || "/usr/share/backgrounds/yuos/yuos-default.jpg"}`.trim();
        if (!raw)
            return "";
        return raw.startsWith("file://") ? raw : `file://${raw}`;
    }

    readonly property string hyprQueryScript:
        "import glob,json,os,socket\n"
        + "rt=os.environ.get('XDG_RUNTIME_DIR') or f'/run/user/{os.getuid()}'\n"
        + "socks=sorted(glob.glob(os.path.join(rt,'hypr','*','.socket.sock')))\n"
        + "if not socks:\n"
        + " print('{}'); raise SystemExit(0)\n"
        + "def q(c):\n"
        + " s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(socks[0]); s.sendall(c.encode())\n"
        + " b=b''\n"
        + " while True:\n"
        + "  d=s.recv(65536)\n"
        + "  if not d: break\n"
        + "  b+=d\n"
        + " s.close(); return json.loads(b.decode('utf-8','replace'))\n"
        + "print(json.dumps({'monitors':q('j/monitors'),'workspaces':q('j/workspaces'),'clients':q('j/clients')},separators=(',',':')))\n"

    readonly property string hyprSendScript:
        "import glob,os,socket,sys\n"
        + "rt=os.environ.get('XDG_RUNTIME_DIR') or f'/run/user/{os.getuid()}'\n"
        + "socks=sorted(glob.glob(os.path.join(rt,'hypr','*','.socket.sock')))\n"
        + "if socks:\n"
        + " s=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM); s.connect(socks[0]); s.sendall(sys.argv[1].encode()); s.recv(256); s.close()\n"

    function refreshHypr(): void {
        if (hyprQueryProc.running) {
            hyprQueryPending = true;
            return;
        }
        hyprQueryProc.running = true;
    }

    function hyprSend(cmd: string, refreshAfter: bool): void {
        Quickshell.execDetached(["/usr/bin/python3", "-c", hyprSendScript, cmd]);
        if (refreshAfter)
            delayedRefreshTimer.restart();
    }

    function addSpace(): void {
        hyprSend("eval _G.yuos_add_space()", true);
    }

    function removeSpace(wsId: int): void {
        if (savedSpaces.length <= 1)
            return;
        savedSpaces = savedSpaces.filter(id => id !== wsId);
        liveWorkspaces = liveWorkspaces.filter(ws => ws?.id !== wsId);
        hyprSend(`eval _G.yuos_remove_space(${wsId})`, true);
    }

    function focusWorkspace(wsId: int): void {
        liveActiveWsId = wsId;
        hyprSend(`dispatch workspace ${wsId}`, true);
    }

    function focusWindow(address: string, tl: var): void {
        if (address)
            hyprSend(`dispatch focuswindow address:${address}`, false);
        else if (tl)
            tl.activate();
    }

    function closeWindow(address: string, tl: var): void {
        if (address)
            hyprSend(`dispatch closewindow address:${address}`, true);
        else if (tl) {
            tl.close();
            delayedRefreshTimer.restart();
        }
    }

    function parseSpaces(raw: string): void {
        const seen = new Set();
        const out = [];
        for (const token of `${raw || ""}`.split(/[^0-9]+/)) {
            const n = parseInt(token, 10);
            if (!isNaN(n) && n >= 1 && n <= 16 && !seen.has(n)) {
                seen.add(n);
                out.push(n);
            }
        }
        out.sort((a, b) => a - b);
        savedSpaces = out.length > 0 ? out : [1];
    }

    function open(): void {
        spacesFile.reload();
        refreshHypr();
        selectedKey = "";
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
            spacesFile.reload();
            refreshHypr();
            selectedKey = "";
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

    function syncOpenFlag(): void {
        openStateFile.setText(active ? "1" : "0");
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
        } else if (msg === "spaces") {
            spacesFile.reload();
            refreshHypr();
        }
    }

    Component.onCompleted: {
        syncOpenFlag();
        refreshHypr();
    }

    Timer {
        id: delayedRefreshTimer
        interval: 60
        onTriggered: {
            spacesFile.reload();
            root.refreshHypr();
        }
    }

    Process {
        id: hyprQueryProc

        command: ["/usr/bin/python3", "-c", root.hyprQueryScript]
        stdout: StdioCollector { id: hyprQueryOut }
        onExited: exitCode => {
            if (exitCode === 0) {
                try {
                    const data = JSON.parse(hyprQueryOut.text);
                    if (data && typeof data === "object") {
                        const mons = Array.isArray(data.monitors) ? data.monitors : [];
                        const wss = Array.isArray(data.workspaces) ? data.workspaces : [];
                        const cls = Array.isArray(data.clients) ? data.clients : [];
                        root.liveMonitors = mons;
                        root.liveWorkspaces = wss;
                        root.liveClients = cls;
                        const focused = mons.find(m => m.focused) ?? mons[0];
                        const wsId = focused?.activeWorkspace?.id;
                        if (typeof wsId === "number" && wsId >= 1)
                            root.liveActiveWsId = wsId;
                        root.hyprRev += 1;
                    }
                } catch (error) {}
            }
            if (root.hyprQueryPending) {
                root.hyprQueryPending = false;
                root.refreshHypr();
            }
        }
    }

    FileView {
        id: openStateFile
        path: `${root.cacheDir}/mc-open`
        printErrors: false
        atomicWrites: false
    }

    FileView {
        id: gestureFile
        path: `${root.cacheDir}/mc-gesture`
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.handleGesturePayload(text())
    }

    FileView {
        id: spacesFile
        path: `${root.cacheDir}/spaces`
        printErrors: false
        watchChanges: true
        onFileChanged: reload()
        onLoaded: root.parseSpaces(text())
    }

    IpcHandler {
        target: "overview"

        function open(): void {
            root.open();
        }

        function close(): void {
            root.close();
        }

        function toggle(): void {
            root.toggle();
        }

        function scrub(progress: real): void {
            root.scrub(progress);
        }

        function settle(shouldOpen: bool): void {
            root.settle(shouldOpen);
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
            property var snapshotCards: []
            property var snapshotMiniByWs: ({})
            property int snapshotWsId: -1
            property int snapshotRev: -1

            screen: modelData
            name: "yuos-mission-control"
            visible: root.active || root.scrubbing || progress > 0.005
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
                    duration: 320
                    easing.type: Easing.OutCubic
                }
            }

            ListModel {
                id: spacesModel
            }

            readonly property int activeWsId: root.liveActiveWsId > 0 ? root.liveActiveWsId : Hypr.activeWsId
            readonly property var workspaceIds: {
                const _r = root.hyprRev;
                const seen = new Set();
                const ids = [];
                for (const id of root.savedSpaces) {
                    if (id >= 1 && !seen.has(id)) {
                        seen.add(id);
                        ids.push(id);
                    }
                }
                for (const ws of root.liveWorkspaces) {
                    const id = ws?.id;
                    if (typeof id === "number" && id >= 1 && !seen.has(id)) {
                        seen.add(id);
                        ids.push(id);
                    }
                }
                if (activeWsId >= 1 && !seen.has(activeWsId)) {
                    seen.add(activeWsId);
                    ids.push(activeWsId);
                }
                ids.sort((a, b) => a - b);
                return ids.length > 0 ? ids : [1];
            }
            readonly property int spacesBarH: 132
            readonly property int thumbH: 80
            readonly property int thumbW: {
                const sw = Math.max(640, overlay.width > 0 ? overlay.width : overlay.screen.width);
                const sh = Math.max(400, overlay.height > 0 ? overlay.height : overlay.screen.height);
                const baseW = Math.max(108, Math.min(156, Math.round(thumbH * (sw / sh))));
                const count = Math.max(1, workspaceIds.length);
                const maxTotal = Math.max(240, sw - 180);
                const perSlot = Math.floor((maxTotal - (count - 1) * 18) / count);
                return Math.max(68, Math.min(baseW, perSlot));
            }
            readonly property real labelOpacity: Math.max(0, Math.min(1, (progress - 0.52) / 0.48))

            function syncSpacesModel(): void {
                const target = overlay.workspaceIds;
                for (let i = spacesModel.count - 1; i >= 0; --i) {
                    if (!target.includes(spacesModel.get(i).wsId))
                        spacesModel.remove(i);
                }
                for (let i = 0; i < target.length; ++i) {
                    const id = target[i];
                    if (i >= spacesModel.count || spacesModel.get(i).wsId !== id)
                        spacesModel.insert(i, { wsId: id });
                }
            }

            function clientsForWs(wsId: int): var {
                const out = [];
                for (const c of root.liveClients) {
                    if (!c || !c.mapped || c.hidden)
                        continue;
                    if (c.workspace?.id === wsId)
                        out.push(c);
                }
                return out;
            }

            function buildCards(): void {
                const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values)
                    ? ToplevelManager.toplevels.values
                    : [];
                const usedAll = new Set();

                function matchWayland(c, usedSet) {
                    const cls = `${c["class"] ?? ""}`.trim().toLowerCase();
                    const title = `${c.title ?? ""}`.trim();
                    for (let i = 0; i < wlList.length; ++i) {
                        if (usedSet.has(i))
                            continue;
                        const tl = wlList[i];
                        const appId = `${tl.appId ?? ""}`.trim().toLowerCase();
                        const tlTitle = `${tl.title ?? ""}`.trim();
                        if (title && tlTitle === title && (!cls || appId === cls || Quiet.dockId(appId) === Quiet.dockId(cls))) {
                            usedSet.add(i);
                            return tl;
                        }
                    }
                    for (let i = 0; i < wlList.length; ++i) {
                        if (usedSet.has(i))
                            continue;
                        const tl = wlList[i];
                        const appId = `${tl.appId ?? ""}`.trim().toLowerCase();
                        if (cls && (appId === cls || Quiet.dockId(appId) === Quiet.dockId(cls))) {
                            usedSet.add(i);
                            return tl;
                        }
                    }
                    return null;
                }

                let monX = 0;
                let monY = 0;
                for (const m of root.liveMonitors) {
                    if (m.name === overlay.screen.name) {
                        monX = m.x || 0;
                        monY = m.y || 0;
                        break;
                    }
                }

                const screenW = Math.max(640, overlay.width > 0 ? overlay.width : overlay.screen.width);
                const screenH = Math.max(400, overlay.height > 0 ? overlay.height : overlay.screen.height);

                const wlByAddr = new Map();
                for (const id of overlay.workspaceIds) {
                    for (const c of clientsForWs(id))
                        wlByAddr.set(c.address, matchWayland(c, usedAll));
                }

                const miniMap = {};
                const tw = overlay.thumbW;
                const th = overlay.thumbH;
                for (const id of overlay.workspaceIds) {
                    const wins = clientsForWs(id);
                    const minis = [];
                    for (let i = 0; i < wins.length; ++i) {
                        const c = wins[i];
                        const at = c.at || [0, 0];
                        const sz = c.size || [960, 640];
                        const rx = Math.max(0, Math.min(tw - 10, Math.round(((at[0] - monX) / screenW) * tw)));
                        const ry = Math.max(0, Math.min(th - 8, Math.round(((at[1] - monY) / screenH) * th)));
                        const rw = Math.max(16, Math.min(tw - rx, Math.round((sz[0] / screenW) * tw)));
                        const rh = Math.max(12, Math.min(th - ry, Math.round((sz[1] / screenH) * th)));
                        const desktopId = Quiet.dockId(c["class"] ?? "") || (c["class"] ?? "");
                        const fh = typeof c.focusHistoryID === "number" ? c.focusHistoryID : i;
                        minis.push({
                            key: `${id}-${c.address || i}`,
                            x: rx,
                            y: ry,
                            width: rw,
                            height: rh,
                            active: fh === 0,
                            zOrder: 100 - fh,
                            desktopId,
                            wayland: wlByAddr.get(c.address) ?? null
                        });
                    }
                    miniMap[id] = minis;
                }
                snapshotMiniByWs = miniMap;

                const wsWins = clientsForWs(overlay.activeWsId);
                snapshotWsId = overlay.activeWsId;
                snapshotRev = root.hyprRev;

                const n = wsWins.length;
                if (n === 0) {
                    snapshotCards = [];
                    return;
                }

                const stageX = 56;
                const stageY = overlay.spacesBarH + 24;
                const areaW = Math.max(320, screenW - stageX * 2);
                const areaH = Math.max(200, screenH - stageY - 72);

                const cols = n <= 1 ? 1 : (n <= 2 ? 2 : (n <= 4 ? 2 : (n <= 6 ? 3 : (n <= 9 ? 3 : Math.ceil(Math.sqrt(n))))));
                const rows = Math.ceil(n / cols);
                const gap = 28;
                const footerH = 28;

                const rawCellW = (areaW - gap * (cols - 1)) / cols;
                const rawCellH = (areaH - gap * (rows - 1)) / rows;
                const cellW = n === 1 ? Math.min(rawCellW, areaW * 0.66) : rawCellW;
                const cellH = n === 1 ? Math.min(rawCellH, areaH * 0.70) : rawCellH;

                const totalH = rows * cellH + (rows - 1) * gap;
                const originY = stageY + Math.max(0, (areaH - totalH) / 2);

                const result = [];
                for (let idx = 0; idx < n; ++idx) {
                    const c = wsWins[idx];
                    const row = Math.floor(idx / cols);
                    const col = idx % cols;
                    const rowCount = row === rows - 1 ? (n - row * cols) : cols;
                    const rowW = rowCount * cellW + (rowCount - 1) * gap;
                    const rowOriginX = stageX + Math.max(0, (areaW - rowW) / 2);

                    const at = c.at || [Math.round((screenW - 960) / 2), Math.round((screenH - 640) / 2)];
                    const sz = c.size || [960, 640];
                    const startW = Math.max(120, sz[0] > 0 ? sz[0] : 960);
                    const startH = Math.max(90, sz[1] > 0 ? sz[1] : 640);
                    const startX = (at[0] || 0) - monX;
                    const startY = (at[1] || 0) - monY;

                    const aspect = startW / startH;
                    const maxPW = Math.max(80, cellW - 12);
                    const maxPH = Math.max(60, cellH - footerH - 12);
                    let pw = maxPW;
                    let ph = pw / aspect;
                    if (ph > maxPH) {
                        ph = maxPH;
                        pw = ph * aspect;
                    }

                    const targetW = Math.round(pw);
                    const targetH = Math.round(ph);
                    const targetX = Math.round(rowOriginX + col * (cellW + gap) + (cellW - targetW) / 2);
                    const targetY = Math.round(originY + row * (cellH + gap) + (cellH - footerH - targetH) / 2);
                    const desktopId = Quiet.dockId(c["class"] ?? "") || (c["class"] ?? "");
                    const fh = typeof c.focusHistoryID === "number" ? c.focusHistoryID : idx;

                    result.push({
                        key: c.address || `${desktopId}-${idx}`,
                        address: c.address || "",
                        title: c.title || Quiet.title(desktopId),
                        desktopId,
                        active: fh === 0,
                        baseZ: 200 - fh,
                        wayland: wlByAddr.get(c.address) ?? null,
                        startX,
                        startY,
                        startW,
                        startH,
                        targetX,
                        targetY,
                        targetW,
                        targetH,
                        captureW: Math.min(startW, Math.max(targetW, 640)),
                        captureH: Math.min(startH, Math.max(targetH, 420))
                    });
                }
                snapshotCards = result;
            }

            Component.onCompleted: syncSpacesModel()

            onVisibleChanged: {
                if (visible) {
                    syncSpacesModel();
                    buildCards();
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                } else {
                    snapshotCards = [];
                    snapshotMiniByWs = ({});
                    snapshotWsId = -1;
                    snapshotRev = -1;
                    root.selectedKey = "";
                }
            }

            onActiveWsIdChanged: {
                if (overlay.visible && overlay.activeWsId !== overlay.snapshotWsId)
                    buildCards();
            }

            onWorkspaceIdsChanged: {
                syncSpacesModel();
                if (overlay.visible)
                    buildCards();
            }

            Connections {
                target: root
                function onActiveChanged(): void {
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                }
                function onHyprRevChanged(): void {
                    if (overlay.visible) {
                        overlay.syncSpacesModel();
                        overlay.buildCards();
                    }
                }
            }

            Item {
                id: keyCatcher

                anchors.fill: parent
                focus: true
                Keys.onEscapePressed: root.close()

                Rectangle {
                    anchors.fill: parent
                    color: "#090c12"
                    opacity: 0.74 * overlay.progress

                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.close()
                    }
                }

                // Unified dark frosted Spaces bar (matching macOS Mission Control)
                Rectangle {
                    id: spacesStrip

                    x: 0
                    y: Math.round(-overlay.spacesBarH * (1 - overlay.progress))
                    width: parent.width
                    height: overlay.spacesBarH
                    color: "#8c11151f"
                    opacity: Math.min(1, overlay.progress * 1.45)
                    z: 2000

                    Rectangle {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        height: 1
                        color: "#22ffffff"
                    }

                    ListView {
                        id: spacesList

                        readonly property real desiredWidth: Math.min(
                            Math.max(overlay.thumbW, spacesModel.count * overlay.thumbW + Math.max(0, spacesModel.count - 1) * 18),
                            Math.max(overlay.thumbW, parent.width - 144)
                        )

                        anchors.verticalCenter: parent.verticalCenter
                        anchors.verticalCenterOffset: 2
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: desiredWidth
                        height: overlay.thumbH + 28
                        orientation: ListView.Horizontal
                        spacing: 18
                        interactive: contentWidth > width
                        clip: false
                        model: spacesModel

                        Behavior on width {
                            NumberAnimation {
                                duration: 240
                                easing.type: Easing.OutCubic
                            }
                        }

                        add: Transition {
                            ParallelAnimation {
                                NumberAnimation {
                                    property: "opacity"
                                    from: 0
                                    to: 1
                                    duration: 240
                                    easing.type: Easing.OutCubic
                                }
                                NumberAnimation {
                                    property: "scale"
                                    from: 0.72
                                    to: 1.0
                                    duration: 260
                                    easing.type: Easing.OutCubic
                                }
                            }
                        }

                        remove: Transition {
                            ParallelAnimation {
                                NumberAnimation {
                                    property: "opacity"
                                    to: 0
                                    duration: 180
                                    easing.type: Easing.InCubic
                                }
                                NumberAnimation {
                                    property: "scale"
                                    to: 0.65
                                    duration: 180
                                    easing.type: Easing.InCubic
                                }
                            }
                        }

                        displaced: Transition {
                            NumberAnimation {
                                properties: "x,y"
                                duration: 240
                                easing.type: Easing.OutCubic
                            }
                        }

                        delegate: Item {
                            id: spaceSlot

                            required property int wsId
                            readonly property bool isActive: overlay.activeWsId === wsId
                            readonly property bool hovered: spaceMouse.containsMouse || removeSpaceMouse.containsMouse
                            readonly property var miniWins: overlay.snapshotMiniByWs[wsId] ?? []

                            width: overlay.thumbW
                            height: overlay.thumbH + 28

                            Rectangle {
                                id: thumbFrame

                                anchors.top: parent.top
                                anchors.topMargin: 4
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: overlay.thumbW
                                height: overlay.thumbH
                                radius: 7
                                color: "#151923"
                                clip: true
                                scale: spaceSlot.hovered ? 1.03 : 1.0

                                Behavior on scale {
                                    NumberAnimation {
                                        duration: 120
                                        easing.type: Easing.OutCubic
                                    }
                                }

                                Image {
                                    anchors.fill: parent
                                    source: root.wallpaperUrl
                                    fillMode: Image.PreserveAspectCrop
                                    asynchronous: true
                                    smooth: true
                                }

                                Repeater {
                                    model: spaceSlot.miniWins

                                    delegate: Rectangle {
                                        id: miniCard

                                        required property var modelData
                                        x: miniCard.modelData.x
                                        y: miniCard.modelData.y
                                        width: miniCard.modelData.width
                                        height: miniCard.modelData.height
                                        z: miniCard.modelData.zOrder
                                        radius: 3
                                        color: "#f01b202b"
                                        border.width: 0.75
                                        border.color: miniCard.modelData.active ? "#c8ffffff" : "#55000000"
                                        clip: true

                                        ScreencopyView {
                                            id: miniLive

                                            anchors.fill: parent
                                            captureSource: overlay.visible ? miniCard.modelData.wayland : null
                                            live: false
                                            paintCursor: false
                                            constraintSize: Qt.size(
                                                Math.max(180, miniCard.width * 2),
                                                Math.max(120, miniCard.height * 2)
                                            )
                                            visible: hasContent
                                        }

                                        Image {
                                            anchors.centerIn: parent
                                            width: Math.min(18, parent.width - 4, parent.height - 4)
                                            height: width
                                            sourceSize: Qt.size(24, 24)
                                            source: Quiet.icon(miniCard.modelData.desktopId)
                                            fillMode: Image.PreserveAspectFit
                                            visible: !miniLive.hasContent && width >= 8
                                            opacity: 0.92
                                        }
                                    }
                                }

                                MouseArea {
                                    id: spaceMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    onClicked: {
                                        if (spaceSlot.isActive)
                                            root.close();
                                        else
                                            root.focusWorkspace(spaceSlot.wsId);
                                    }
                                }
                            }

                            Rectangle {
                                anchors.fill: thumbFrame
                                anchors.margins: -2
                                radius: 9
                                color: "transparent"
                                border.width: spaceSlot.isActive ? 2 : (spaceSlot.hovered ? 1.5 : 1)
                                border.color: spaceSlot.isActive
                                    ? "#e6ffffff"
                                    : (spaceSlot.hovered ? "#80ffffff" : "#2cffffff")
                                scale: thumbFrame.scale
                            }

                            Rectangle {
                                visible: spacesModel.count > 1 && spaceSlot.hovered
                                x: -6
                                y: -3
                                width: 20
                                height: 20
                                radius: 10
                                color: removeSpaceMouse.containsMouse ? "#e5484d" : "#e62a303d"
                                border.width: 1
                                border.color: "#66ffffff"
                                z: 5

                                Text {
                                    anchors.centerIn: parent
                                    text: "\u00d7"
                                    color: "#ffffff"
                                    font.pixelSize: 12
                                    font.weight: Font.Medium
                                }

                                MouseArea {
                                    id: removeSpaceMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: root.removeSpace(spaceSlot.wsId)
                                }
                            }

                            Text {
                                anchors.top: thumbFrame.bottom
                                anchors.topMargin: 6
                                anchors.horizontalCenter: parent.horizontalCenter
                                text: `Desktop ${spaceSlot.wsId}`
                                color: spaceSlot.isActive ? "#f5f7fa" : "#a8b2c2"
                                font.pixelSize: 11
                                font.weight: spaceSlot.isActive ? Font.DemiBold : Font.Normal
                                textFormat: Text.PlainText
                            }
                        }
                    }

                    // macOS-style circular add-space button anchored at the right edge of the Spaces bar.
                    Rectangle {
                        id: addSpaceBtn

                        visible: spacesModel.count < 16
                        anchors.right: parent.right
                        anchors.rightMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.verticalCenterOffset: -8
                        width: 36
                        height: 36
                        radius: 18
                        color: addSpaceMouse.pressed
                            ? "#42ffffff"
                            : (addSpaceMouse.containsMouse ? "#30ffffff" : "#1cffffff")
                        border.width: 1
                        border.color: addSpaceMouse.containsMouse ? "#60ffffff" : "#34ffffff"
                        scale: addSpaceMouse.pressed ? 0.92 : (addSpaceMouse.containsMouse ? 1.08 : 1.0)

                        Behavior on scale {
                            NumberAnimation {
                                duration: 120
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on color {
                            ColorAnimation {
                                duration: 120
                            }
                        }

                        Rectangle {
                            anchors.centerIn: parent
                            width: 14
                            height: 1.5
                            radius: 0.75
                            color: "#f2f5fa"
                        }

                        Rectangle {
                            anchors.centerIn: parent
                            width: 1.5
                            height: 14
                            radius: 0.75
                            color: "#f2f5fa"
                        }

                        MouseArea {
                            id: addSpaceMouse

                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: root.addSpace()
                        }
                    }
                }

                Item {
                    anchors.fill: parent

                    Repeater {
                        model: overlay.snapshotCards

                        delegate: Item {
                            id: cardSlot

                            required property var modelData
                            readonly property real p: overlay.progress
                            readonly property bool hovered: root.active && !root.scrubbing && (cardMouse.containsMouse || closeMouse.containsMouse)
                            readonly property bool isSelected: root.selectedKey !== "" && root.selectedKey === modelData.key

                            x: modelData.startX + (modelData.targetX - modelData.startX) * p
                            y: modelData.startY + (modelData.targetY - modelData.startY) * p
                            width: modelData.startW + (modelData.targetW - modelData.startW) * p
                            height: modelData.startH + (modelData.targetH - modelData.startH) * p
                            z: isSelected ? 1000 : (hovered ? 500 : modelData.baseZ)
                            scale: hovered ? 1.022 : 1.0

                            Behavior on scale {
                                NumberAnimation {
                                    duration: 120
                                    easing.type: Easing.OutCubic
                                }
                            }

                            Rectangle {
                                id: frame

                                anchors.fill: parent
                                radius: 12
                                color: "#12151c"
                                clip: true

                                ScreencopyView {
                                    id: livePreview

                                    anchors.fill: parent
                                    captureSource: overlay.visible ? cardSlot.modelData.wayland : null
                                    live: overlay.visible && root.active && !root.scrubbing && overlay.progress >= 0.99
                                    paintCursor: false
                                    constraintSize: Qt.size(Math.round(cardSlot.modelData.captureW), Math.round(cardSlot.modelData.captureH))
                                    visible: hasContent
                                }

                                Image {
                                    anchors.centerIn: parent
                                    width: 56
                                    height: 56
                                    sourceSize: Qt.size(56, 56)
                                    source: Quiet.icon(cardSlot.modelData.desktopId)
                                    fillMode: Image.PreserveAspectFit
                                    visible: !livePreview.hasContent
                                    opacity: 0.85
                                }
                            }

                            Rectangle {
                                anchors.fill: frame
                                anchors.margins: -2
                                radius: 14
                                color: "transparent"
                                border.width: cardSlot.hovered ? 2.5 : 1.5
                                border.color: cardSlot.hovered
                                    ? "#e6ffffff"
                                    : (cardSlot.modelData.active ? "#88ffffff" : "#34ffffff")
                                opacity: overlay.progress
                            }

                            MouseArea {
                                id: cardMouse

                                anchors.fill: frame
                                hoverEnabled: true
                                onClicked: {
                                    const addr = cardSlot.modelData.address;
                                    const tl = cardSlot.modelData.wayland;
                                    root.selectedKey = cardSlot.modelData.key;
                                    root.focusWindow(addr, tl);
                                    root.close();
                                }
                            }

                            Rectangle {
                                visible: cardSlot.hovered
                                anchors.top: frame.top
                                anchors.right: frame.right
                                anchors.topMargin: 8
                                anchors.rightMargin: 8
                                width: 24
                                height: 24
                                radius: 12
                                color: closeMouse.containsMouse ? "#e5484d" : "#cc181c24"
                                border.width: 1
                                border.color: "#44ffffff"
                                z: 4

                                Text {
                                    anchors.centerIn: parent
                                    text: "\u00d7"
                                    color: "#ffffff"
                                    font.pixelSize: 14
                                    font.weight: Font.Medium
                                }

                                MouseArea {
                                    id: closeMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    onClicked: root.closeWindow(cardSlot.modelData.address, cardSlot.modelData.wayland)
                                }
                            }

                            Row {
                                anchors.top: frame.bottom
                                anchors.topMargin: 8
                                anchors.horizontalCenter: frame.horizontalCenter
                                spacing: 6
                                width: Math.min(implicitWidth, Math.max(40, cardSlot.width - 8))
                                opacity: overlay.labelOpacity

                                Image {
                                    width: 16
                                    height: 16
                                    sourceSize: Qt.size(16, 16)
                                    source: Quiet.icon(cardSlot.modelData.desktopId)
                                    fillMode: Image.PreserveAspectFit
                                    anchors.verticalCenter: parent.verticalCenter
                                }

                                Text {
                                    text: cardSlot.modelData.title
                                    color: "#eef2f7"
                                    font.pixelSize: 12
                                    font.weight: Font.Medium
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    width: Math.min(implicitWidth, Math.max(20, cardSlot.width - 34))
                                    anchors.verticalCenter: parent.verticalCenter
                                    textFormat: Text.PlainText
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
