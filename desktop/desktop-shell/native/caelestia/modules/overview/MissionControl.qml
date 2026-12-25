pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.Config
import Caelestia.I18n
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false
    property bool scrubbing: false
    property real targetProgress: 0
    property string mode: "mission"
    readonly property bool exposeMode: mode === "expose"
    property string exposeAppClass: ""
    property string selectedKey: ""
    property bool closingForSpaceSwitch: false
    property bool suppressWsSlide: false
    property int pendingWorkspaceId: 0
    property string pendingFocusAddress: ""
    property var pendingFocusToplevel: null
    property var savedSpaces: [1]
    property int liveActiveWsId: 1
    property var liveMonitors: []
    property var liveWorkspaces: []
    property var liveClients: []
    property int hyprRev: 0
    property string hyprSockPath: ""
    property string hyprSock2Path: ""
    property string queryBuf: ""
    property bool hyprQueryInFlight: false
    property bool hyprQueryPending: false
    property var hyprCmdQueue: []
    property bool hyprCmdInFlight: false

    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`

    function discoverHyprSockets(): void {
        if (!hyprSockDiscoverProc.running)
            hyprSockDiscoverProc.running = true;
    }

    function refreshHypr(): void {
        if (!hyprSockPath) {
            discoverHyprSockets();
            return;
        }
        if (hyprQueryInFlight) {
            hyprQueryPending = true;
            return;
        }
        hyprQueryInFlight = true;
        queryBuf = "";
        hyprQuerySock.connected = true;
    }

    function flushHyprCmdQueue(): void {
        if (hyprCmdInFlight || hyprCmdQueue.length === 0)
            return;
        if (!hyprSockPath) {
            discoverHyprSockets();
            return;
        }
        hyprCmdInFlight = true;
        hyprCmdSock.connected = true;
    }

    function hyprSend(cmd: string, refreshAfter: bool): void {
        hyprCmdQueue = hyprCmdQueue.concat([cmd]);
        flushHyprCmdQueue();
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
        Wallpapers.removeWorkspaceWallpaper(wsId);
        hyprSend(`eval _G.yuos_remove_space(${wsId})`, true);
    }

    function focusWorkspace(wsId: int): void {
        selectedKey = "";
        pendingFocusAddress = "";
        pendingFocusToplevel = null;
        pendingFocusTimer.stop();
        closingForSpaceSwitch = true;
        pendingWorkspaceId = wsId;
        liveActiveWsId = wsId;
        close();
        pendingWorkspaceTimer.restart();
    }

    function applyPendingWorkspace(): void {
        const wsId = pendingWorkspaceId;
        closingForSpaceSwitch = false;
        if (wsId < 1)
            return;
        pendingWorkspaceId = 0;
        hyprSend(`eval hl.dispatch(hl.dsp.focus({ workspace = ${wsId} }))`, true);
    }

    function reorderSpaces(oldIds: var, newIds: var): void {
        if (!Array.isArray(oldIds) || !Array.isArray(newIds) || oldIds.length !== newIds.length || oldIds.length < 2)
            return;
        let changed = false;
        const remap = {};
        for (let i = 0; i < oldIds.length; ++i) {
            remap[oldIds[i]] = newIds[i];
            if (oldIds[i] !== newIds[i])
                changed = true;
        }
        if (!changed)
            return;
        Wallpapers.reorderWorkspaceWallpapers(oldIds, newIds);
        const nextClients = root.liveClients.map(c => {
            const wid = c?.workspace?.id;
            if (typeof wid === "number" && (wid in remap)) {
                const dst = remap[wid];
                return Object.assign({}, c, { workspace: { id: dst, name: `${dst}` } });
            }
            return c;
        });
        root.liveClients = nextClients;
        if (root.liveActiveWsId in remap) {
            root.suppressWsSlide = true;
            root.liveActiveWsId = remap[root.liveActiveWsId];
            root.suppressWsSlide = false;
        }
        root.hyprRev += 1;
        const srcLua = oldIds.join(",");
        const dstLua = newIds.join(",");
        hyprSend(
            `eval local src={${srcLua}}; local dst={${dstLua}}; local b={}; local aw=hl.get_active_workspace(); local cur=aw and aw.id or 0; local nxt=0; for i=1,#src do local ws=hl.get_workspace(src[i]); b[i]=ws and ws:get_windows() or {}; if src[i]==cur then nxt=dst[i] end end; for i=1,#src do if src[i]~=dst[i] then for _,w in ipairs(b[i]) do hl.dispatch(hl.dsp.window.move({ workspace = dst[i], follow = false, window = w })) end end end; if nxt>0 and nxt~=cur then hl.dispatch(hl.dsp.focus({ workspace = nxt })) end`,
            true
        );
    }

    function moveWindowToWorkspace(address: string, wsId: int): void {
        if (!address || wsId < 1)
            return;
        let changed = false;
        const nextClients = root.liveClients.map(c => {
            if (c && c.address === address) {
                changed = true;
                return Object.assign({}, c, { workspace: { id: wsId, name: `${wsId}` } });
            }
            return c;
        });
        if (changed) {
            root.liveClients = nextClients;
            root.hyprRev += 1;
        }
        hyprSend(
            `eval hl.dispatch(hl.dsp.window.move({ workspace = ${wsId}, follow = false, window = "address:${address}" }))`,
            true
        );
    }

    function moveWindowToNewSpace(address: string, nextId: int): void {
        if (!address || nextId < 1 || nextId > 16)
            return;
        if (!savedSpaces.includes(nextId)) {
            const nextSpaces = savedSpaces.concat([nextId]);
            nextSpaces.sort((a, b) => a - b);
            savedSpaces = nextSpaces;
        }
        const nextClients = root.liveClients.map(c => {
            if (c && c.address === address)
                return Object.assign({}, c, { workspace: { id: nextId, name: `${nextId}` } });
            return c;
        });
        root.liveClients = nextClients;
        root.hyprRev += 1;
        hyprSend(
            `eval _G.yuos_add_space(); hl.dispatch(hl.dsp.window.move({ workspace = ${nextId}, follow = false, window = "address:${address}" }))`,
            true
        );
    }

    function focusWindow(address: string, tl: var): void {
        if (address) {
            hyprSend(
                `eval hl.dispatch(hl.dsp.window.alter_zorder({ mode = "top", window = "address:${address}" })); hl.dispatch(hl.dsp.focus({ window = "address:${address}" }))`,
                false
            );
        } else if (tl) {
            tl.activate();
        }
    }

    function applyPendingFocus(clearAfter: bool): void {
        if (pendingFocusAddress || pendingFocusToplevel)
            focusWindow(pendingFocusAddress, pendingFocusToplevel);
        if (clearAfter) {
            pendingFocusAddress = "";
            pendingFocusToplevel = null;
        }
    }

    function selectAndClose(address: string, tl: var): void {
        closingForSpaceSwitch = false;
        pendingWorkspaceId = 0;
        pendingWorkspaceTimer.stop();
        pendingFocusAddress = address || "";
        pendingFocusToplevel = tl ?? null;
        if (address)
            hyprSend(`eval hl.dispatch(hl.dsp.window.alter_zorder({ mode = "top", window = "address:${address}" }))`, false);
        close();
        pendingFocusTimer.restart();
    }

    function closeWindow(address: string, tl: var): void {
        if (address)
            hyprSend(`eval hl.dispatch(hl.dsp.window.close({ window = "address:${address}" }))`, true);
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

    function open(nextMode: string, appClass: string): void {
        ShellState.launchpadCloseRequested();
        mode = nextMode === "expose" ? "expose" : "mission";
        exposeAppClass = mode === "expose" ? (appClass || "") : "";
        spacesFile.reload();
        refreshHypr();
        selectedKey = "";
        closingForSpaceSwitch = false;
        pendingWorkspaceId = 0;
        pendingWorkspaceTimer.stop();
        pendingFocusAddress = "";
        pendingFocusToplevel = null;
        pendingFocusTimer.stop();
        scrubbing = false;
        active = true;
        targetProgress = 0;
        syncOpenFlag();
        Qt.callLater(() => {
            if (root.active && !root.scrubbing)
                root.targetProgress = 1;
        });
    }

    function openExpose(appClass: string): void {
        open("expose", appClass || "");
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
            open("mission", "");
    }

    function toggleExpose(): void {
        if (active && exposeMode)
            close();
        else
            openExpose("");
    }

    function scrub(p: real, nextMode: string, appClass: string): void {
        const clamped = Math.max(0, Math.min(1, p));
        const resolvedMode = nextMode === "expose" ? "expose" : (nextMode === "mission" ? "mission" : mode);
        if (!scrubbing && !active && clamped > 0) {
            ShellState.launchpadCloseRequested();
            mode = resolvedMode;
            exposeAppClass = resolvedMode === "expose" ? (appClass || "") : "";
            spacesFile.reload();
            refreshHypr();
            selectedKey = "";
            closingForSpaceSwitch = false;
            pendingWorkspaceId = 0;
            pendingWorkspaceTimer.stop();
            pendingFocusAddress = "";
            pendingFocusToplevel = null;
            pendingFocusTimer.stop();
        } else if (resolvedMode === "expose" && appClass) {
            exposeAppClass = appClass;
        }
        scrubbing = true;
        targetProgress = clamped;
    }

    function settle(shouldOpen: bool, nextMode: string): void {
        if (nextMode === "expose" || nextMode === "mission")
            mode = nextMode;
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
        openStateFile.setText(active ? (exposeMode ? "2" : "1") : "0");
    }

    function handleGesturePayload(raw: string): void {
        const msg = (raw || "").trim();
        if (msg.startsWith("scrub:")) {
            const rest = msg.slice(6);
            if (rest.startsWith("expose:") || rest.startsWith("mission:")) {
                const firstColon = rest.indexOf(":");
                const gMode = rest.slice(0, firstColon);
                const afterMode = rest.slice(firstColon + 1);
                const secondColon = afterMode.indexOf(":");
                const valStr = secondColon >= 0 ? afterMode.slice(0, secondColon) : afterMode;
                const appClass = secondColon >= 0 ? afterMode.slice(secondColon + 1) : "";
                const v = parseFloat(valStr);
                if (!isNaN(v))
                    scrub(v, gMode, appClass);
            } else {
                const v = parseFloat(rest);
                if (!isNaN(v))
                    scrub(v, "mission", "");
            }
        } else if (msg === "settle:expose:1") {
            settle(true, "expose");
        } else if (msg === "settle:expose:0") {
            settle(false, "expose");
        } else if (msg === "settle:mission:1" || msg === "settle:1") {
            settle(true, "mission");
        } else if (msg === "settle:mission:0" || msg === "settle:0") {
            settle(false, "mission");
        } else if (msg === "spaces") {
            spacesFile.reload();
            refreshHypr();
        }
    }

    function handleHyprEvent(line: string): void {
        if (!line)
            return;
        if (line.startsWith("custom>>yuos-mc:")) {
            handleGesturePayload(line.slice("custom>>yuos-mc:".length));
            return;
        }
        const sep = line.indexOf(">>");
        if (sep <= 0)
            return;
        const ev = line.slice(0, sep);
        const evData = line.slice(sep + 2);
        if (ev === "workspacev2" || ev === "workspace") {
            const wsId = parseInt(evData.split(",")[0], 10);
            if (!isNaN(wsId) && wsId >= 1 && wsId !== root.liveActiveWsId)
                root.liveActiveWsId = wsId;
        }
        if (ev === "openwindow" || ev === "closewindow" || ev === "movewindow" || ev === "movewindowv2"
            || ev === "workspace" || ev === "workspacev2" || ev === "focusedmon" || ev === "focusedmonv2"
            || ev === "activewindow" || ev === "activewindowv2" || ev === "createworkspace"
            || ev === "destroyworkspace" || ev === "windowtitlev2" || ev === "fullscreen"
            || ev === "changefloatingmode") {
            hyprRefreshDebounce.restart();
        }
    }

    function applyBatchReply(raw: string): void {
        const parts = raw.split("\n\n\n");
        if (parts.length < 3)
            return;
        try {
            const mons = JSON.parse(parts[0]);
            const wss = JSON.parse(parts[1]);
            const cls = JSON.parse(parts[2]);
            root.liveMonitors = Array.isArray(mons) ? mons : [];
            root.liveWorkspaces = Array.isArray(wss) ? wss : [];
            root.liveClients = Array.isArray(cls) ? cls : [];
            const focused = root.liveMonitors.find(m => m.focused) ?? root.liveMonitors[0];
            const wsId = focused?.activeWorkspace?.id;
            if (typeof wsId === "number" && wsId >= 1)
                root.liveActiveWsId = wsId;
            root.hyprRev += 1;
        } catch (error) {}
    }

    Component.onCompleted: {
        syncOpenFlag();
        discoverHyprSockets();
    }

    Connections {
        target: ShellState
        function onMissionControlCloseRequested(): void {
            if (root.active || root.scrubbing)
                root.close();
        }
    }

    Timer {
        id: hyprReconnectTimer
        interval: 1000
        onTriggered: root.discoverHyprSockets()
    }

    Timer {
        id: hyprRefreshDebounce
        interval: 25
        onTriggered: root.refreshHypr()
    }

    Timer {
        id: pendingFocusTimer
        interval: 40
        onTriggered: root.applyPendingFocus(false)
    }

    Timer {
        id: pendingWorkspaceTimer
        interval: 30
        onTriggered: root.applyPendingWorkspace()
    }

    Timer {
        id: delayedRefreshTimer
        interval: 50
        onTriggered: {
            spacesFile.reload();
            root.refreshHypr();
        }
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
                root.refreshHypr();
                root.flushHyprCmdQueue();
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

    Socket {
        id: hyprQuerySock

        path: root.hyprSockPath
        parser: SplitParser {
            splitMarker: ""
            onRead: chunk => {
                root.queryBuf += chunk;
            }
        }
        onConnectedChanged: {
            if (connected) {
                write("[[BATCH]]j/monitors;j/workspaces;j/clients");
                flush();
            } else if (root.hyprQueryInFlight) {
                const payload = root.queryBuf;
                root.queryBuf = "";
                root.hyprQueryInFlight = false;
                if (payload)
                    root.applyBatchReply(payload);
                if (root.hyprQueryPending) {
                    root.hyprQueryPending = false;
                    root.refreshHypr();
                }
            }
        }
        onError: {
            if (!connected && root.hyprQueryInFlight) {
                root.queryBuf = "";
                root.hyprQueryInFlight = false;
                root.hyprQueryPending = false;
                hyprReconnectTimer.restart();
            }
        }
    }

    Socket {
        id: hyprCmdSock

        path: root.hyprSockPath
        parser: SplitParser {
            splitMarker: ""
        }
        onConnectedChanged: {
            if (connected) {
                if (root.hyprCmdQueue.length > 0) {
                    const nextCmd = root.hyprCmdQueue[0];
                    root.hyprCmdQueue = root.hyprCmdQueue.slice(1);
                    write(nextCmd);
                    flush();
                } else {
                    connected = false;
                }
            } else if (root.hyprCmdInFlight) {
                root.hyprCmdInFlight = false;
                if (root.hyprCmdQueue.length > 0)
                    root.flushHyprCmdQueue();
            }
        }
        onError: {
            if (!connected && root.hyprCmdInFlight) {
                root.hyprCmdInFlight = false;
                root.hyprCmdQueue = [];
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
        property bool initialized: false
        path: `${root.cacheDir}/mc-gesture`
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
            root.open("mission", "");
        }

        function openExpose(): void {
            root.openExpose("");
        }

        function close(): void {
            root.close();
        }

        function toggle(): void {
            root.toggle();
        }

        function toggleExpose(): void {
            root.toggleExpose();
        }

        function scrub(progress: real): void {
            root.scrub(progress, "mission", "");
        }

        function settle(shouldOpen: bool): void {
            root.settle(shouldOpen, "mission");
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
            property bool stageReady: false
            property bool captureTimedOut: false
            property real progress: overlay.stageReady ? root.targetProgress : 0
            property var waylandByKey: ({})
            property var snapshotMiniByWs: ({})
            property string snapshotMiniSig: ""
            property int snapshotWsId: -1
            property string dragKey: ""
            property string dragAddress: ""
            property real dragPointerX: 0
            property real dragPointerY: 0
            property real dragGrabOffsetX: 0
            property real dragGrabOffsetY: 0
            property int dropTargetWsId: 0
            property bool reflowAnimating: false
            property int spaceDragWsId: 0
            property real spaceDragContentX: 0
            property real spaceDragGrabX: 0
            property bool spaceDropSettling: false
            property int prevWsId: 0
            property int wsSlideDir: 1
            property real wsSlideX: 0
            readonly property real wsSlideStride: overlay.stageW + 48

            screen: modelData
            name: "yuos-mission-control"
            visible: root.active || root.scrubbing || (!root.closingForSpaceSwitch && progress > 0.005)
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
                enabled: !root.scrubbing && !root.closingForSpaceSwitch
                NumberAnimation {
                    duration: Motion.ms(260)
                    easing.type: Easing.OutCubic
                }
            }

            ListModel {
                id: spacesModel
            }

            ListModel {
                id: cardsModel
            }

            Timer {
                id: captureFallbackTimer
                interval: 120
                onTriggered: {
                    overlay.captureTimedOut = true;
                    overlay.updateStageReady();
                }
            }

            Timer {
                id: reflowAnimTimer
                interval: 220
                onTriggered: overlay.reflowAnimating = false
            }

            Timer {
                id: spaceDropSettleTimer
                interval: 200
                onTriggered: overlay.spaceDropSettling = false
            }

            NumberAnimation {
                id: wsSlideAnim

                target: overlay
                property: "wsSlideX"
                to: 0
                duration: Motion.ms(320)
                easing.type: Easing.OutQuart
                onFinished: {
                    overlay.prevWsId = 0;
                    overlay.wsSlideX = 0;
                    if (overlay.visible && (root.active || root.scrubbing))
                        overlay.buildCards();
                }
            }

            function clearSpaceDrag(animateSettle: bool): void {
                if (animateSettle) {
                    spaceDropSettling = true;
                    spaceDropSettleTimer.restart();
                } else {
                    spaceDropSettleTimer.stop();
                    spaceDropSettling = false;
                }
                spaceDragWsId = 0;
            }

            function cancelSpaceDrag(): void {
                clearSpaceDrag(true);
                syncSpacesModel();
            }

            function finishSpaceDrag(): void {
                const oldIds = [];
                for (let i = 0; i < spacesModel.count; ++i)
                    oldIds.push(spacesModel.get(i).wsId);
                const newIds = oldIds.slice().sort((a, b) => a - b);
                let changed = false;
                for (let i = 0; i < oldIds.length; ++i) {
                    if (oldIds[i] !== newIds[i]) {
                        changed = true;
                        break;
                    }
                }
                clearSpaceDrag(true);
                if (!changed)
                    return;
                for (let i = 0; i < newIds.length; ++i)
                    spacesModel.setProperty(i, "wsId", newIds[i]);
                root.reorderSpaces(oldIds, newIds);
            }

            function hitTestDropTarget(px: real, py: real): int {
                if (root.exposeMode || !spacesStrip.visible)
                    return 0;
                if (addSpaceBtn.visible) {
                    const addPt = keyCatcher.mapToItem(addSpaceBtn, px, py);
                    if (addPt.x >= -24 && addPt.x <= addSpaceBtn.width + 24
                        && addPt.y >= -24 && addPt.y <= addSpaceBtn.height + 24) {
                        return -1;
                    }
                }
                const listPt = keyCatcher.mapToItem(spacesList, px, py);
                if (listPt.x >= -10 && listPt.x <= spacesList.width + 10
                    && listPt.y >= -14 && listPt.y <= spacesList.height + 14) {
                    const maxX = Math.max(1, spacesList.contentWidth - 1);
                    const cx = Math.max(1, Math.min(maxX, listPt.x + spacesList.contentX));
                    const cy = Math.max(1, Math.min(Math.max(1, spacesList.height - 1), listPt.y));
                    const hit = spacesList.itemAt(cx, cy)
                        ?? spacesList.itemAt(Math.max(1, cx - 10), cy)
                        ?? spacesList.itemAt(Math.min(maxX, cx + 10), cy);
                    if (hit && typeof hit.wsId === "number" && hit.wsId >= 1)
                        return hit.wsId;
                }
                return 0;
            }

            function clearDrag(animateReflow: bool): void {
                if (animateReflow) {
                    reflowAnimating = true;
                    reflowAnimTimer.restart();
                } else {
                    reflowAnimTimer.stop();
                    reflowAnimating = false;
                }
                dragKey = "";
                dragAddress = "";
                dropTargetWsId = 0;
            }

            function finishDrag(): void {
                const addr = dragAddress;
                const target = dropTargetWsId;
                clearDrag(true);
                if (!addr)
                    return;
                if (target === -1 && spacesModel.count < 16) {
                    const used = new Set(overlay.workspaceIds);
                    let nextId = 1;
                    while (used.has(nextId) && nextId <= 16)
                        nextId += 1;
                    if (nextId <= 16)
                        root.moveWindowToNewSpace(addr, nextId);
                } else if (target > 0 && target !== overlay.activeWsId) {
                    root.moveWindowToWorkspace(addr, target);
                }
            }

            function updateStageReady(): void {
                if (!overlay.visible) {
                    stageReady = false;
                    return;
                }
                if (stageReady)
                    return;
                if (captureTimedOut || cardsModel.count === 0) {
                    stageReady = true;
                    return;
                }
                if (cardRepeater.count < cardsModel.count)
                    return;
                for (let i = 0; i < cardRepeater.count; ++i) {
                    const item = cardRepeater.itemAt(i);
                    if (!item || !item.previewReady)
                        return;
                }
                stageReady = true;
            }

            function syncCardsModel(cards: var, wlMap: var): void {
                overlay.waylandByKey = wlMap;
                const wanted = new Set();
                for (let i = 0; i < cards.length; ++i)
                    wanted.add(cards[i].key);
                for (let i = cardsModel.count - 1; i >= 0; --i) {
                    if (!wanted.has(cardsModel.get(i).key))
                        cardsModel.remove(i);
                }
                for (let i = 0; i < cards.length; ++i) {
                    const entry = cards[i];
                    let curIdx = -1;
                    for (let j = i; j < cardsModel.count; ++j) {
                        if (cardsModel.get(j).key === entry.key) {
                            curIdx = j;
                            break;
                        }
                    }
                    if (curIdx === -1) {
                        cardsModel.insert(i, entry);
                    } else {
                        if (curIdx !== i)
                            cardsModel.move(curIdx, i, 1);
                        cardsModel.set(i, entry);
                    }
                }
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
            readonly property int stageW: Math.max(640, (overlay.screen?.width ?? 0) > 0 ? overlay.screen.width : overlay.width)
            readonly property int stageH: Math.max(400, (overlay.screen?.height ?? 0) > 0 ? overlay.screen.height : overlay.height)
            readonly property int spacesBarH: 132
            readonly property int thumbH: 80
            readonly property int thumbW: {
                const sw = overlay.stageW;
                const sh = overlay.stageH;
                const baseW = Math.max(108, Math.min(156, Math.round(thumbH * (sw / sh))));
                const count = Math.max(1, workspaceIds.length);
                const maxTotal = Math.max(240, sw - 180);
                const perSlot = Math.floor((maxTotal - (count - 1) * 18) / count);
                return Math.max(68, Math.min(baseW, perSlot));
            }
            readonly property real labelOpacity: Math.max(0, Math.min(1, (progress - 0.52) / 0.48))

            function syncSpacesModel(): void {
                if (spaceDragWsId > 0)
                    return;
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

            function appGroupKey(cls: string): string {
                const raw = `${cls ?? ""}`.trim();
                if (!raw)
                    return "";
                const dock = `${Quiet.dockId(raw) ?? ""}`.trim().toLowerCase();
                return dock || raw.toLowerCase();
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

                const screenW = overlay.stageW;
                const screenH = overlay.stageH;

                const wlByAddr = new Map();
                for (const id of overlay.workspaceIds) {
                    for (const c of clientsForWs(id))
                        wlByAddr.set(c.address, matchWayland(c, usedAll));
                }

                const isExpose = root.exposeMode;
                if (!isExpose) {
                    const miniMap = {};
                    const miniSigParts = [];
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
                            const k = `${id}-${c.address || i}`;
                            minis.push({
                                key: k,
                                x: rx,
                                y: ry,
                                width: rw,
                                height: rh,
                                active: fh === 0,
                                zOrder: 100 - fh,
                                desktopId,
                                wayland: wlByAddr.get(c.address) ?? null
                            });
                            miniSigParts.push(`${k}:${rx},${ry},${rw},${rh},${fh}`);
                        }
                        miniMap[id] = minis;
                    }
                    const miniSig = miniSigParts.join("|");
                    if (miniSig !== snapshotMiniSig) {
                        snapshotMiniSig = miniSig;
                        snapshotMiniByWs = miniMap;
                    }
                } else if (snapshotMiniSig !== "") {
                    snapshotMiniSig = "";
                    snapshotMiniByWs = ({});
                }

                const allWsWins = clientsForWs(overlay.activeWsId);
                let wsWins = allWsWins;
                if (isExpose && allWsWins.length > 0) {
                    let targetKey = appGroupKey(root.exposeAppClass);
                    if (!targetKey) {
                        let bestFh = Number.MAX_SAFE_INTEGER;
                        for (const c of allWsWins) {
                            const fh = typeof c.focusHistoryID === "number" ? c.focusHistoryID : Number.MAX_SAFE_INTEGER - 1;
                            if (fh < bestFh) {
                                bestFh = fh;
                                targetKey = appGroupKey(c["class"] ?? "");
                            }
                        }
                    }
                    if (targetKey) {
                        const filtered = allWsWins.filter(c => appGroupKey(c["class"] ?? "") === targetKey);
                        if (filtered.length > 0)
                            wsWins = filtered;
                    }
                }
                snapshotWsId = overlay.activeWsId;

                const stageX = 56;
                const stageY = isExpose ? 64 : (overlay.spacesBarH + 24);
                const areaW = Math.max(320, screenW - stageX * 2);
                const areaH = Math.max(200, screenH - stageY - 72);
                const gap = 28;
                const footerH = 28;

                const result = [];
                const wlMap = {};

                function appendWsCards(wsId, wins) {
                    const n = wins.length;
                    if (n === 0)
                        return;
                    const cols = n <= 1 ? 1 : (n <= 2 ? 2 : (n <= 4 ? 2 : (n <= 6 ? 3 : (n <= 9 ? 3 : Math.ceil(Math.sqrt(n))))));
                    const rows = Math.ceil(n / cols);
                    const rawCellW = (areaW - gap * (cols - 1)) / cols;
                    const rawCellH = (areaH - gap * (rows - 1)) / rows;
                    const cellW = n === 1 ? Math.min(rawCellW, areaW * 0.66) : rawCellW;
                    const cellH = n === 1 ? Math.min(rawCellH, areaH * 0.70) : rawCellH;
                    const totalH = rows * cellH + (rows - 1) * gap;
                    const originY = stageY + Math.max(0, (areaH - totalH) / 2);

                    for (let idx = 0; idx < n; ++idx) {
                        const c = wins[idx];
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
                        const cardKey = c.address || `${desktopId}-${idx}`;
                        wlMap[cardKey] = wlByAddr.get(c.address) ?? null;

                        result.push({
                            key: cardKey,
                            wsId,
                            address: c.address || "",
                            title: c.title || Quiet.title(desktopId),
                            desktopId,
                            active: fh === 0,
                            baseZ: 200 - fh,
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
                }

                if (!isExpose && overlay.prevWsId > 0 && overlay.prevWsId !== overlay.activeWsId)
                    appendWsCards(overlay.prevWsId, clientsForWs(overlay.prevWsId));
                appendWsCards(overlay.activeWsId, wsWins);

                syncCardsModel(result, wlMap);
                updateStageReady();
            }

            Component.onCompleted: syncSpacesModel()

            onVisibleChanged: {
                if (visible) {
                    wsSlideAnim.stop();
                    prevWsId = 0;
                    wsSlideX = 0;
                    stageReady = false;
                    captureTimedOut = false;
                    syncSpacesModel();
                    buildCards();
                    captureFallbackTimer.restart();
                    updateStageReady();
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                } else {
                    captureFallbackTimer.stop();
                    wsSlideAnim.stop();
                    prevWsId = 0;
                    wsSlideX = 0;
                    clearDrag(false);
                    clearSpaceDrag(false);
                    stageReady = false;
                    captureTimedOut = false;
                    cardsModel.clear();
                    waylandByKey = ({});
                    snapshotMiniByWs = ({});
                    snapshotMiniSig = "";
                    snapshotWsId = -1;
                    root.selectedKey = "";
                    root.exposeAppClass = "";
                    if (root.pendingWorkspaceId > 0)
                        pendingWorkspaceTimer.restart();
                    else
                        root.applyPendingFocus(true);
                }
            }

            onActiveWsIdChanged: {
                if (!overlay.visible || !(root.active || root.scrubbing))
                    return;
                const prev = overlay.snapshotWsId;
                const next = overlay.activeWsId;
                if (next === prev)
                    return;
                if (!root.exposeMode && !root.closingForSpaceSwitch && !root.suppressWsSlide && root.active && !root.scrubbing && prev >= 1) {
                    wsSlideAnim.stop();
                    overlay.prevWsId = prev;
                    overlay.wsSlideDir = next > prev ? 1 : -1;
                    overlay.wsSlideX = overlay.wsSlideDir * overlay.wsSlideStride;
                    buildCards();
                    wsSlideAnim.restart();
                } else {
                    wsSlideAnim.stop();
                    overlay.prevWsId = 0;
                    overlay.wsSlideX = 0;
                    buildCards();
                }
            }

            onWorkspaceIdsChanged: syncSpacesModel()

            onStageWChanged: {
                if (overlay.visible && (root.active || root.scrubbing))
                    buildCards();
            }

            onStageHChanged: {
                if (overlay.visible && (root.active || root.scrubbing))
                    buildCards();
            }

            Connections {
                target: root
                function onActiveChanged(): void {
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                }
                function onModeChanged(): void {
                    if (overlay.visible && (root.active || root.scrubbing))
                        overlay.buildCards();
                }
                function onExposeAppClassChanged(): void {
                    if (overlay.visible && (root.active || root.scrubbing) && root.exposeMode)
                        overlay.buildCards();
                }
                function onHyprRevChanged(): void {
                    if (overlay.visible && (root.active || root.scrubbing)) {
                        overlay.syncSpacesModel();
                        overlay.buildCards();
                    }
                }
            }

            Item {
                id: keyCatcher

                anchors.fill: parent
                focus: true
                Keys.onEscapePressed: {
                    if (overlay.spaceDragWsId > 0)
                        overlay.cancelSpaceDrag();
                    else if (overlay.dragKey !== "")
                        overlay.clearDrag(true);
                    else
                        root.close();
                }

                // Black gap visible between horizontally sliding desktops (matching Hyprland gaps_workspaces = 48).
                Rectangle {
                    anchors.fill: parent
                    color: "#000000"
                    visible: overlay.prevWsId > 0
                    opacity: backdrop.opacity
                }

                // Outgoing desktop wallpaper during horizontal space-switch slide.
                Rectangle {
                    id: outgoingBackdrop

                    visible: overlay.prevWsId > 0
                    x: overlay.wsSlideX - overlay.wsSlideDir * overlay.wsSlideStride
                    y: 0
                    width: parent.width
                    height: parent.height
                    color: "#151923"
                    opacity: backdrop.opacity

                    Image {
                        anchors.fill: parent
                        source: overlay.prevWsId > 0 ? Wallpapers.urlForWorkspace(overlay.prevWsId) : ""
                        fillMode: Image.PreserveAspectCrop
                        sourceSize: Qt.size(overlay.stageW, overlay.stageH)
                        smooth: true
                        cache: true
                    }

                    Rectangle {
                        anchors.fill: parent
                        color: "#0b0f18"
                        opacity: 0.22 * overlay.progress
                    }
                }

                // Opaque desktop wallpaper backdrop (macOS-style) so underlying real windows
                // never bleed through or double-up behind the fanned-out previews.
                Rectangle {
                    id: backdrop

                    x: overlay.wsSlideX
                    y: 0
                    width: parent.width
                    height: parent.height
                    color: "#151923"
                    opacity: overlay.stageReady
                        ? (root.closingForSpaceSwitch ? overlay.progress : Math.min(1, overlay.progress * 5.0))
                        : 0

                    Image {
                        anchors.fill: parent
                        source: Wallpapers.urlForWorkspace(overlay.activeWsId)
                        fillMode: Image.PreserveAspectCrop
                        sourceSize: Qt.size(overlay.stageW, overlay.stageH)
                        smooth: true
                        cache: true
                    }

                    Rectangle {
                        anchors.fill: parent
                        color: "#0b0f18"
                        opacity: 0.22 * overlay.progress
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            if (overlay.dragKey === "" && overlay.spaceDragWsId === 0)
                                root.close();
                        }
                    }
                }

                // Unified dark frosted Spaces bar (matching macOS Mission Control; hidden in App Exposé)
                Item {
                    id: spacesStrip

                    visible: !root.exposeMode
                    x: 0
                    y: Math.round(-overlay.spacesBarH * (1 - overlay.progress))
                    width: parent.width
                    height: overlay.spacesBarH
                    opacity: overlay.stageReady ? Math.min(1, overlay.progress * 1.45) : 0
                    z: 2000

                    // Keep the Spaces bar backdrop uninterrupted while desktops slide horizontally underneath.
                    Item {
                        anchors.fill: parent
                        clip: true
                        visible: overlay.prevWsId > 0

                        Image {
                            x: 0
                            y: -spacesStrip.y
                            width: overlay.stageW
                            height: overlay.stageH
                            source: Wallpapers.urlForWorkspace(overlay.activeWsId)
                            fillMode: Image.PreserveAspectCrop
                            sourceSize: Qt.size(overlay.stageW, overlay.stageH)
                            smooth: true
                            cache: true
                        }

                        Rectangle {
                            anchors.fill: parent
                            color: "#0b0f18"
                            opacity: 0.22 * overlay.progress
                        }
                    }

                    Rectangle {
                        anchors.fill: parent
                        color: "#8c11151f"
                    }

                    Rectangle {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        height: 1
                        color: overlay.dragKey !== "" ? "#44ffffff" : "#22ffffff"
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
                                duration: Motion.ms(240)
                                easing.type: Easing.OutCubic
                            }
                        }

                        add: Transition {
                            ParallelAnimation {
                                NumberAnimation {
                                    property: "opacity"
                                    from: 0
                                    to: 1
                                    duration: Motion.ms(240)
                                    easing.type: Easing.OutCubic
                                }
                                NumberAnimation {
                                    property: "scale"
                                    from: 0.72
                                    to: 1.0
                                    duration: Motion.ms(260)
                                    easing.type: Easing.OutCubic
                                }
                            }
                        }

                        remove: Transition {
                            ParallelAnimation {
                                NumberAnimation {
                                    property: "opacity"
                                    to: 0
                                    duration: Motion.ms(180)
                                    easing.type: Easing.InCubic
                                }
                                NumberAnimation {
                                    property: "scale"
                                    to: 0.65
                                    duration: Motion.ms(180)
                                    easing.type: Easing.InCubic
                                }
                            }
                        }

                        displaced: Transition {
                            NumberAnimation {
                                properties: "x,y"
                                duration: Motion.ms(240)
                                easing.type: Easing.OutCubic
                            }
                        }

                        delegate: Item {
                            id: spaceSlot

                            required property int index
                            required property int wsId
                            readonly property bool isActive: overlay.activeWsId === wsId
                            readonly property bool isSpaceDragged: overlay.spaceDragWsId > 0 && overlay.spaceDragWsId === wsId
                            readonly property bool isDropTarget: overlay.dragKey !== "" && overlay.dropTargetWsId === wsId && !isActive
                            readonly property bool hovered: overlay.dragKey === "" && overlay.spaceDragWsId === 0 && (spaceMouse.containsMouse || removeSpaceMouse.containsMouse)
                            readonly property var miniWins: overlay.snapshotMiniByWs[wsId] ?? []
                            readonly property int displayWsId: overlay.spaceDragWsId > 0
                                ? (overlay.workspaceIds[spaceSlot.index] ?? spaceSlot.wsId)
                                : spaceSlot.wsId

                            width: overlay.thumbW
                            height: overlay.thumbH + 28
                            z: isSpaceDragged ? 500 : 1

                            Item {
                                id: slotBody

                                x: spaceSlot.isSpaceDragged ? (overlay.spaceDragContentX - overlay.spaceDragGrabX - spaceSlot.x) : 0
                                y: spaceSlot.isSpaceDragged ? -4 : 0
                                width: parent.width
                                height: parent.height

                                Behavior on x {
                                    enabled: overlay.spaceDropSettling && !spaceSlot.isSpaceDragged
                                    NumberAnimation {
                                        duration: Motion.ms(180)
                                        easing.type: Easing.OutCubic
                                    }
                                }

                                Behavior on y {
                                    enabled: !spaceSlot.isSpaceDragged
                                    NumberAnimation {
                                        duration: Motion.ms(140)
                                        easing.type: Easing.OutCubic
                                    }
                                }

                                ClippingRectangle {
                                    id: thumbFrame

                                    anchors.top: parent.top
                                    anchors.topMargin: 4
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    width: overlay.thumbW
                                    height: overlay.thumbH
                                    radius: 7
                                    antialiasing: true
                                    color: "#151923"
                                    scale: spaceSlot.isSpaceDragged ? 1.08 : (spaceSlot.isDropTarget ? 1.09 : (spaceSlot.hovered ? 1.03 : 1.0))

                                    Behavior on scale {
                                        NumberAnimation {
                                            duration: Motion.ms(120)
                                            easing.type: Easing.OutCubic
                                        }
                                    }

                                    Image {
                                        anchors.fill: parent
                                        source: Wallpapers.urlForWorkspace(spaceSlot.wsId)
                                        fillMode: Image.PreserveAspectCrop
                                        sourceSize: Qt.size(overlay.thumbW * 2, overlay.thumbH * 2)
                                        asynchronous: true
                                        smooth: true
                                    }

                                    Repeater {
                                        model: spaceSlot.miniWins

                                        delegate: ClippingRectangle {
                                            id: miniCard

                                            required property var modelData
                                            x: miniCard.modelData.x
                                            y: miniCard.modelData.y
                                            width: miniCard.modelData.width
                                            height: miniCard.modelData.height
                                            z: miniCard.modelData.zOrder
                                            radius: 3
                                            antialiasing: true
                                            contentUnderBorder: true
                                            color: miniLive.hasContent ? "transparent" : "#f01b202b"
                                            border.width: 1
                                            border.color: miniCard.modelData.active ? "#c8ffffff" : "#55000000"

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

                                    Rectangle {
                                        anchors.fill: parent
                                        color: "#334da3ff"
                                        visible: spaceSlot.isDropTarget
                                        z: 500
                                    }
                                }

                                Rectangle {
                                    anchors.fill: thumbFrame
                                    anchors.margins: -2
                                    radius: 9
                                    color: "transparent"
                                    border.width: (spaceSlot.isDropTarget || spaceSlot.isSpaceDragged) ? 2.5 : (spaceSlot.isActive ? 2 : (spaceSlot.hovered ? 1.5 : 1))
                                    border.color: spaceSlot.isDropTarget
                                        ? "#7cc4ff"
                                        : (spaceSlot.isSpaceDragged || spaceSlot.isActive
                                            ? "#e6ffffff"
                                            : (spaceSlot.hovered ? "#80ffffff" : "#2cffffff"))
                                    scale: thumbFrame.scale
                                }

                                Text {
                                    anchors.top: thumbFrame.bottom
                                    anchors.topMargin: 6
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: Tr.tr("Desktop %1").arg(spaceSlot.displayWsId)
                                    color: (spaceSlot.isActive || spaceSlot.isSpaceDragged) ? "#f5f7fa" : "#a8b2c2"
                                    font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                                    font.weight: (spaceSlot.isActive || spaceSlot.isSpaceDragged) ? Font.DemiBold : Font.Normal
                                    textFormat: Text.PlainText
                                }
                            }

                            MouseArea {
                                id: spaceMouse

                                property real pressX: 0
                                property real pressY: 0
                                property real grabOffX: 0
                                property bool dragging: false

                                anchors.fill: parent
                                hoverEnabled: true
                                preventStealing: true
                                cursorShape: dragging ? Qt.ClosedHandCursor : Qt.PointingHandCursor

                                onPressed: mouse => {
                                    const pt = spaceMouse.mapToItem(spacesList, mouse.x, mouse.y);
                                    pressX = pt.x;
                                    pressY = pt.y;
                                    grabOffX = (pt.x + spacesList.contentX) - spaceSlot.x;
                                    dragging = false;
                                }

                                onPositionChanged: mouse => {
                                    if (!(mouse.buttons & Qt.LeftButton))
                                        return;
                                    if (!root.active || root.scrubbing || root.exposeMode || overlay.progress < 0.99 || overlay.dragKey !== "" || spacesModel.count < 2)
                                        return;
                                    const pt = spaceMouse.mapToItem(spacesList, mouse.x, mouse.y);
                                    if (!dragging) {
                                        if (Math.hypot(pt.x - pressX, pt.y - pressY) < 8)
                                            return;
                                        dragging = true;
                                        spaceDropSettleTimer.stop();
                                        overlay.spaceDropSettling = false;
                                        overlay.spaceDragGrabX = grabOffX;
                                        overlay.spaceDragWsId = spaceSlot.wsId;
                                    }
                                    const minCX = grabOffX - 24;
                                    const maxCX = Math.max(minCX, spacesList.contentWidth - overlay.thumbW + grabOffX + 24);
                                    const cx = Math.max(minCX, Math.min(maxCX, pt.x + spacesList.contentX));
                                    overlay.spaceDragContentX = cx;
                                    const stride = overlay.thumbW + spacesList.spacing;
                                    const centerX = cx - grabOffX + overlay.thumbW / 2;
                                    const targetIdx = Math.max(0, Math.min(spacesModel.count - 1, Math.floor(centerX / Math.max(1, stride))));
                                    const curIdx = spaceSlot.index;
                                    if (curIdx >= 0 && targetIdx !== curIdx)
                                        spacesModel.move(curIdx, targetIdx, 1);
                                }

                                onReleased: {
                                    if (dragging) {
                                        dragging = false;
                                        overlay.finishSpaceDrag();
                                    } else if (spaceMouse.containsMouse) {
                                        if (spaceSlot.isActive)
                                            root.close();
                                        else
                                            root.focusWorkspace(spaceSlot.wsId);
                                    }
                                }

                                onCanceled: {
                                    if (dragging) {
                                        dragging = false;
                                        overlay.cancelSpaceDrag();
                                    }
                                }
                            }

                            Rectangle {
                                visible: spacesModel.count > 1 && spaceSlot.hovered && overlay.dragKey === "" && overlay.spaceDragWsId === 0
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
                                    font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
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
                        }
                    }

                    // macOS-style circular add-space button anchored at the right edge of the Spaces bar.
                    Rectangle {
                        id: addSpaceBtn

                        readonly property bool isDropTarget: overlay.dragKey !== "" && overlay.dropTargetWsId === -1

                        visible: spacesModel.count < 16
                        anchors.right: parent.right
                        anchors.rightMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.verticalCenterOffset: -8
                        width: 36
                        height: 36
                        radius: 18
                        color: isDropTarget
                            ? "#484da3ff"
                            : (addSpaceMouse.pressed
                                ? "#42ffffff"
                                : (addSpaceMouse.containsMouse ? "#30ffffff" : "#1cffffff"))
                        border.width: isDropTarget ? 2 : 1
                        border.color: isDropTarget
                            ? "#7cc4ff"
                            : (addSpaceMouse.containsMouse ? "#60ffffff" : "#34ffffff")
                        scale: isDropTarget
                            ? 1.18
                            : (addSpaceMouse.pressed ? 0.92 : (addSpaceMouse.containsMouse ? 1.08 : 1.0))

                        Behavior on scale {
                            NumberAnimation {
                                duration: Motion.ms(120)
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on color {
                            ColorAnimation {
                                duration: Motion.ms(120)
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

                Repeater {
                    id: cardRepeater

                    model: cardsModel
                    onCountChanged: overlay.updateStageReady()

                    delegate: Item {
                        id: cardSlot

                        required property string key
                        required property int wsId
                        required property string address
                        required property string title
                        required property string desktopId
                        required property bool active
                        required property int baseZ
                        required property real startX
                        required property real startY
                        required property real startW
                        required property real startH
                        required property real targetX
                        required property real targetY
                        required property real targetW
                        required property real targetH
                        required property real captureW
                        required property real captureH

                        readonly property var waylandObj: overlay.waylandByKey[cardSlot.key] ?? null
                        readonly property bool previewReady: livePreview.hasContent || !cardSlot.waylandObj || overlay.captureTimedOut
                        readonly property real p: overlay.progress
                        readonly property bool isDragged: overlay.dragKey !== "" && overlay.dragKey === cardSlot.key
                        readonly property bool hovered: overlay.dragKey === "" && root.active && !root.scrubbing && (cardMouse.containsMouse || closeMouse.containsMouse)
                        readonly property bool isSelected: root.selectedKey !== "" && root.selectedKey === cardSlot.key
                        readonly property bool isOutgoingWs: overlay.prevWsId > 0 && cardSlot.wsId === overlay.prevWsId
                        readonly property bool holdAtTarget: root.closingForSpaceSwitch || isOutgoingWs || (root.selectedKey !== "" && !isSelected)
                        readonly property real wsOffsetX: isOutgoingWs
                            ? (overlay.wsSlideX - overlay.wsSlideDir * overlay.wsSlideStride)
                            : overlay.wsSlideX
                        readonly property real restX: (holdAtTarget ? targetX : (startX + (targetX - startX) * p)) + wsOffsetX
                        readonly property real restY: holdAtTarget ? targetY : (startY + (targetY - startY) * p)
                        readonly property real restW: holdAtTarget ? targetW : (startW + (targetW - startW) * p)
                        readonly property real restH: holdAtTarget ? targetH : (startH + (targetH - startH) * p)
                        readonly property real dragShrinkT: isDragged
                            ? Math.max(0, Math.min(1, (overlay.spacesBarH + 140 - overlay.dragPointerY) / 140))
                            : 0
                        readonly property real dragMinScale: Math.max(0.22, Math.min(0.42, (overlay.thumbW * 1.15) / Math.max(1, width)))
                        readonly property real dragScale: 0.96 + (dragMinScale - 0.96) * dragShrinkT

                        x: isDragged ? (overlay.dragPointerX - overlay.dragGrabOffsetX * dragScale - width / 2) : restX
                        y: isDragged ? (overlay.dragPointerY - overlay.dragGrabOffsetY * dragScale - height / 2) : restY
                        width: restW
                        height: restH
                        z: isDragged ? 3000 : (isSelected ? 1000 : (hovered ? 500 : baseZ))
                        opacity: (overlay.stageReady && previewReady)
                            ? (isDragged
                                ? 0.92
                                : (root.closingForSpaceSwitch
                                    ? overlay.progress
                                    : (root.selectedKey !== "" && !isSelected ? overlay.progress * overlay.progress : 1)))
                            : 0
                        scale: isDragged ? dragScale : (hovered ? 1.022 : 1.0)

                        onPreviewReadyChanged: overlay.updateStageReady()
                        Component.onCompleted: overlay.updateStageReady()
                        Component.onDestruction: {
                            if (overlay.dragKey === cardSlot.key)
                                overlay.clearDrag(false);
                        }

                        Behavior on x {
                            enabled: overlay.reflowAnimating && !cardSlot.isDragged
                            NumberAnimation {
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on y {
                            enabled: overlay.reflowAnimating && !cardSlot.isDragged
                            NumberAnimation {
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on width {
                            enabled: overlay.reflowAnimating && !cardSlot.isDragged
                            NumberAnimation {
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on height {
                            enabled: overlay.reflowAnimating && !cardSlot.isDragged
                            NumberAnimation {
                                duration: Motion.ms(200)
                                easing.type: Easing.OutCubic
                            }
                        }

                        Behavior on scale {
                            enabled: !cardSlot.isDragged
                            NumberAnimation {
                                duration: Motion.ms(150)
                                easing.type: Easing.OutCubic
                            }
                        }

                        ClippingRectangle {
                            id: frame

                            anchors.fill: parent
                            radius: 12
                            antialiasing: true
                            color: livePreview.hasContent
                                ? "transparent"
                                : (cardSlot.waylandObj && !overlay.captureTimedOut ? "transparent" : "#12151c")

                            ScreencopyView {
                                id: livePreview

                                anchors.fill: parent
                                captureSource: overlay.visible ? cardSlot.waylandObj : null
                                live: overlay.visible && root.active && !root.scrubbing && overlay.progress >= 0.99
                                paintCursor: false
                                constraintSize: Qt.size(Math.round(cardSlot.captureW), Math.round(cardSlot.captureH))
                                visible: hasContent
                            }

                            Image {
                                anchors.centerIn: parent
                                width: 56
                                height: 56
                                sourceSize: Qt.size(56, 56)
                                source: Quiet.icon(cardSlot.desktopId)
                                fillMode: Image.PreserveAspectFit
                                visible: !livePreview.hasContent && (!cardSlot.waylandObj || overlay.captureTimedOut)
                                opacity: 0.85
                            }
                        }

                        Rectangle {
                            anchors.fill: frame
                            anchors.margins: -2
                            radius: 14
                            color: "transparent"
                            border.width: (cardSlot.hovered || cardSlot.isDragged) ? 2.5 : 1.5
                            border.color: cardSlot.isDragged
                                ? (overlay.dropTargetWsId !== 0 && overlay.dropTargetWsId !== overlay.activeWsId ? "#7cc4ff" : "#e6ffffff")
                                : (cardSlot.hovered
                                    ? "#f2ffffff"
                                    : (cardSlot.active ? "#a8ffffff" : "#44000000"))
                            opacity: overlay.progress
                        }

                        MouseArea {
                            id: cardMouse

                            property real pressX: 0
                            property real pressY: 0
                            property real grabOffX: 0
                            property real grabOffY: 0
                            property bool dragging: false

                            anchors.fill: frame
                            enabled: !cardSlot.isOutgoingWs
                            hoverEnabled: true
                            preventStealing: true
                            cursorShape: dragging ? Qt.ClosedHandCursor : Qt.ArrowCursor

                            onPressed: mouse => {
                                const pt = cardMouse.mapToItem(keyCatcher, mouse.x, mouse.y);
                                const sc = cardSlot.scale > 0 ? cardSlot.scale : 1;
                                pressX = pt.x;
                                pressY = pt.y;
                                grabOffX = (pt.x - (cardSlot.x + cardSlot.width / 2)) / sc;
                                grabOffY = (pt.y - (cardSlot.y + cardSlot.height / 2)) / sc;
                                dragging = false;
                            }

                            onPositionChanged: mouse => {
                                if (!(mouse.buttons & Qt.LeftButton))
                                    return;
                                if (!root.active || root.scrubbing || root.exposeMode || overlay.progress < 0.99 || !cardSlot.address)
                                    return;
                                const pt = cardMouse.mapToItem(keyCatcher, mouse.x, mouse.y);
                                if (!dragging) {
                                    if (Math.hypot(pt.x - pressX, pt.y - pressY) < 8)
                                        return;
                                    dragging = true;
                                    reflowAnimTimer.stop();
                                    overlay.reflowAnimating = false;
                                    overlay.dragGrabOffsetX = grabOffX;
                                    overlay.dragGrabOffsetY = grabOffY;
                                    overlay.dragPointerX = pt.x;
                                    overlay.dragPointerY = pt.y;
                                    overlay.dragAddress = cardSlot.address;
                                    overlay.dragKey = cardSlot.key;
                                } else {
                                    overlay.dragPointerX = pt.x;
                                    overlay.dragPointerY = pt.y;
                                }
                                overlay.dropTargetWsId = overlay.hitTestDropTarget(pt.x, pt.y);
                            }

                            onReleased: {
                                if (dragging) {
                                    dragging = false;
                                    overlay.finishDrag();
                                } else if (cardMouse.containsMouse) {
                                    const addr = cardSlot.address;
                                    const tl = cardSlot.waylandObj;
                                    root.selectedKey = cardSlot.key;
                                    root.selectAndClose(addr, tl);
                                }
                            }

                            onCanceled: {
                                if (dragging) {
                                    dragging = false;
                                    overlay.clearDrag(true);
                                }
                            }
                        }

                        Rectangle {
                            visible: cardSlot.hovered && !cardSlot.isDragged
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
                                font.pixelSize: Math.round(14 * GlobalConfig.appearance.font.scale)
                                font.weight: Font.Medium
                            }

                            MouseArea {
                                id: closeMouse

                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: root.closeWindow(cardSlot.address, cardSlot.waylandObj)
                            }
                        }

                        Rectangle {
                            anchors.top: frame.bottom
                            anchors.topMargin: 8
                            anchors.horizontalCenter: frame.horizontalCenter
                            width: Math.min(titleText.width + 39, Math.max(48, cardSlot.width - 8))
                            height: 24
                            radius: 8
                            color: "#8c121620"
                            opacity: cardSlot.isDragged ? 0 : overlay.labelOpacity

                            Row {
                                anchors.centerIn: parent
                                spacing: 6

                                Image {
                                    width: 15
                                    height: 15
                                    sourceSize: Qt.size(16, 16)
                                    source: Quiet.icon(cardSlot.desktopId)
                                    fillMode: Image.PreserveAspectFit
                                    anchors.verticalCenter: parent.verticalCenter
                                }

                                Text {
                                    id: titleText

                                    text: cardSlot.title
                                    color: "#f2f5fa"
                                    font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                                    font.weight: Font.Medium
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    width: Math.min(implicitWidth, Math.max(16, cardSlot.width - 48))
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
