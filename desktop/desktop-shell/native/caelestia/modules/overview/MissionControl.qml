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

    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`
    readonly property string wallpaperUrl: {
        const raw = `${Wallpapers.current || Wallpapers.systemWallpaper || "/usr/share/backgrounds/yuos/yuos-default.jpg"}`.trim();
        if (!raw)
            return "";
        return raw.startsWith("file://") ? raw : `file://${raw}`;
    }

    function hyprEval(code: string): void {
        Quickshell.execDetached([
            "/usr/bin/python3", "-c",
            "import glob,os,socket,sys\n"
            + "s=glob.glob(os.path.join(os.environ.get('XDG_RUNTIME_DIR','/run/user/1000'),'hypr','*','.socket.sock'))\n"
            + "if s:\n"
            + " c=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM);c.connect(s[0]);c.sendall(('eval '+sys.argv[1]).encode());c.recv(64);c.close()\n",
            code
        ]);
    }

    function addSpace(): void {
        hyprEval("_G.yuos_add_space()");
    }

    function removeSpace(wsId: int): void {
        hyprEval(`_G.yuos_remove_space(${wsId})`);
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
        if (!scrubbing && !active && clamped > 0)
            selectedKey = "";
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
        }
    }

    Component.onCompleted: syncOpenFlag()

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
            property int snapshotWinCount: -1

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

            readonly property int activeWsId: Hypr.activeWsId
            readonly property var workspaceIds: {
                const seen = new Set();
                const ids = [];
                for (const id of root.savedSpaces) {
                    if (id >= 1 && !seen.has(id)) {
                        seen.add(id);
                        ids.push(id);
                    }
                }
                for (const ws of Hypr.workspaces.values) {
                    if (ws.id >= 1 && !seen.has(ws.id)) {
                        seen.add(ws.id);
                        ids.push(ws.id);
                    }
                }
                if (activeWsId >= 1 && !seen.has(activeWsId)) {
                    seen.add(activeWsId);
                    ids.push(activeWsId);
                }
                ids.sort((a, b) => a - b);
                return ids.length > 0 ? ids : [1];
            }
            readonly property int spacesBarH: 128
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

            function buildCards(): void {
                const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values)
                    ? ToplevelManager.toplevels.values
                    : [];
                const usedAll = new Set();

                function matchWayland(win, usedSet) {
                    const cls = `${win.lastIpcObject?.class ?? ""}`.trim().toLowerCase();
                    const title = `${win.title ?? ""}`.trim();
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

                const screenW = Math.max(640, overlay.width > 0 ? overlay.width : overlay.screen.width);
                const screenH = Math.max(400, overlay.height > 0 ? overlay.height : overlay.screen.height);

                // Match Wayland toplevels once across all workspaces so both space thumbnails
                // and the main fan-out stage show live window contents.
                const wlByWin = new Map();
                for (const id of overlay.workspaceIds) {
                    for (const w of Hypr.toplevelsForWs(id))
                        wlByWin.set(w, matchWayland(w, usedAll));
                }

                const miniMap = {};
                const tw = overlay.thumbW;
                const th = overlay.thumbH;
                for (const id of overlay.workspaceIds) {
                    const wins = Hypr.toplevelsForWs(id);
                    const minis = [];
                    for (let i = 0; i < wins.length; ++i) {
                        const w = wins[i];
                        const at = w.lastIpcObject?.at ?? [0, 0];
                        const sz = w.lastIpcObject?.size ?? [960, 640];
                        const rx = Math.max(0, Math.min(tw - 10, Math.round((at[0] / screenW) * tw)));
                        const ry = Math.max(0, Math.min(th - 8, Math.round((at[1] / screenH) * th)));
                        const rw = Math.max(16, Math.min(tw - rx, Math.round((sz[0] / screenW) * tw)));
                        const rh = Math.max(12, Math.min(th - ry, Math.round((sz[1] / screenH) * th)));
                        const desktopId = Quiet.dockId(w.lastIpcObject?.class ?? "") || (w.lastIpcObject?.class ?? "");
                        minis.push({
                            key: `${id}-${w.identifier || i}`,
                            x: rx,
                            y: ry,
                            width: rw,
                            height: rh,
                            active: !!w.active,
                            zOrder: w.active ? 50 : (10 + i),
                            desktopId,
                            wayland: wlByWin.get(w) ?? null
                        });
                    }
                    miniMap[id] = minis;
                }
                snapshotMiniByWs = miniMap;

                const wsWins = Hypr.toplevelsForWs(overlay.activeWsId);
                snapshotWsId = overlay.activeWsId;
                snapshotWinCount = wsWins.length;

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
                    const win = wsWins[idx];
                    const row = Math.floor(idx / cols);
                    const col = idx % cols;
                    const rowCount = row === rows - 1 ? (n - row * cols) : cols;
                    const rowW = rowCount * cellW + (rowCount - 1) * gap;
                    const rowOriginX = stageX + Math.max(0, (areaW - rowW) / 2);

                    const at = win.lastIpcObject?.at ?? [Math.round((screenW - 960) / 2), Math.round((screenH - 640) / 2)];
                    const sz = win.lastIpcObject?.size ?? [960, 640];
                    const startW = Math.max(120, sz[0] > 0 ? sz[0] : 960);
                    const startH = Math.max(90, sz[1] > 0 ? sz[1] : 640);
                    const startX = at[0] ?? 0;
                    const startY = at[1] ?? 0;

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
                    const desktopId = Quiet.dockId(win.lastIpcObject?.class ?? "") || (win.lastIpcObject?.class ?? "");

                    result.push({
                        key: win.identifier || `${desktopId}-${idx}`,
                        identifier: win.identifier,
                        title: win.title || Quiet.title(desktopId),
                        desktopId,
                        active: !!win.active,
                        baseZ: win.active ? 50 : (10 + idx),
                        wayland: wlByWin.get(win) ?? null,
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

            onVisibleChanged: {
                if (visible) {
                    buildCards();
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                } else {
                    snapshotCards = [];
                    snapshotMiniByWs = ({});
                    snapshotWsId = -1;
                    snapshotWinCount = -1;
                    root.selectedKey = "";
                }
            }

            onActiveWsIdChanged: {
                if (overlay.visible && overlay.activeWsId !== overlay.snapshotWsId)
                    buildCards();
            }

            onWorkspaceIdsChanged: {
                if (overlay.visible)
                    buildCards();
            }

            Connections {
                target: root
                function onActiveChanged(): void {
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                }
            }

            Connections {
                target: Hypr
                function onDesktopChanged(): void {
                    if (!overlay.visible || (!root.active && !root.scrubbing))
                        return;
                    const count = Hypr.toplevelsForWs(overlay.activeWsId).length;
                    if (overlay.activeWsId !== overlay.snapshotWsId || count !== overlay.snapshotWinCount)
                        overlay.buildCards();
                }
            }

            Item {
                id: keyCatcher

                anchors.fill: parent
                focus: true
                Keys.onEscapePressed: root.close()

                Rectangle {
                    anchors.fill: parent
                    color: Quiet.light ? "#0d1117" : "#090c12"
                    opacity: (Quiet.light ? 0.68 : 0.78) * overlay.progress

                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.close()
                    }
                }

                Rectangle {
                    id: spacesStrip

                    x: 0
                    y: Math.round(-overlay.spacesBarH * (1 - overlay.progress))
                    width: parent.width
                    height: overlay.spacesBarH
                    color: Quiet.light ? "#b8eef1f6" : "#8010141d"
                    opacity: Math.min(1, overlay.progress * 1.45)
                    z: 2000

                    Rectangle {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        height: 1
                        color: Quiet.light ? "#1f000000" : "#1cffffff"
                    }

                    Row {
                        id: spacesBar

                        anchors.centerIn: parent
                        anchors.verticalCenterOffset: 2
                        spacing: 18

                        Repeater {
                            model: overlay.workspaceIds

                            delegate: Item {
                                id: spaceSlot

                                required property int modelData
                                readonly property bool isActive: overlay.activeWsId === modelData
                                readonly property bool hovered: spaceMouse.containsMouse || removeSpaceMouse.containsMouse
                                readonly property var miniWins: overlay.snapshotMiniByWs[modelData] ?? []

                                width: overlay.thumbW
                                height: overlay.thumbH + 24

                                Rectangle {
                                    id: thumbFrame

                                    anchors.top: parent.top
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
                                            color: "#e61b202b"
                                            border.width: 0.75
                                            border.color: miniCard.modelData.active ? "#b8ffffff" : "#58ffffff"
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
                                                Hypr.focusWorkspace(spaceSlot.modelData);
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
                                        ? (Quiet.light ? "#007aff" : "#d8ffffff")
                                        : (spaceSlot.hovered ? "#78ffffff" : "#26ffffff")
                                    scale: thumbFrame.scale
                                }

                                Rectangle {
                                    visible: overlay.workspaceIds.length > 1 && spaceSlot.hovered
                                    x: -7
                                    y: -7
                                    width: 20
                                    height: 20
                                    radius: 10
                                    color: removeSpaceMouse.containsMouse
                                        ? "#e5484d"
                                        : (Quiet.light ? "#e8ffffff" : "#e0282e3b")
                                    border.width: 1
                                    border.color: Quiet.light ? "#30000000" : "#55ffffff"
                                    z: 5

                                    Text {
                                        anchors.centerIn: parent
                                        text: "\u00d7"
                                        color: removeSpaceMouse.containsMouse
                                            ? "#ffffff"
                                            : (Quiet.light ? "#1f2937" : "#f3f4f6")
                                        font.pixelSize: 12
                                        font.weight: Font.Medium
                                    }

                                    MouseArea {
                                        id: removeSpaceMouse

                                        anchors.fill: parent
                                        hoverEnabled: true
                                        onClicked: root.removeSpace(spaceSlot.modelData)
                                    }
                                }

                                Text {
                                    anchors.top: thumbFrame.bottom
                                    anchors.topMargin: 6
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: `Desktop ${spaceSlot.modelData}`
                                    color: Quiet.light
                                        ? (spaceSlot.isActive ? "#11161f" : "#4b5563")
                                        : (spaceSlot.isActive ? "#f5f7fa" : "#b8c0ce")
                                    font.pixelSize: 11
                                    font.weight: spaceSlot.isActive ? Font.DemiBold : Font.Normal
                                    textFormat: Text.PlainText
                                }
                            }
                        }
                    }

                    // macOS-style circular add-space button anchored at the right edge of the Spaces bar.
                    Rectangle {
                        id: addSpaceBtn

                        visible: overlay.workspaceIds.length < 16
                        anchors.right: parent.right
                        anchors.rightMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.verticalCenterOffset: -10
                        width: 34
                        height: 34
                        radius: 17
                        color: addSpaceMouse.pressed
                            ? (Quiet.light ? "#2a000000" : "#3cffffff")
                            : (addSpaceMouse.containsMouse
                                ? (Quiet.light ? "#1c000000" : "#2cffffff")
                                : (Quiet.light ? "#0f000000" : "#18ffffff"))
                        border.width: 1
                        border.color: addSpaceMouse.containsMouse
                            ? (Quiet.light ? "#30000000" : "#4dffffff")
                            : (Quiet.light ? "#1a000000" : "#28ffffff")
                        scale: addSpaceMouse.pressed ? 0.94 : (addSpaceMouse.containsMouse ? 1.06 : 1.0)

                        Behavior on scale {
                            NumberAnimation {
                                duration: 110
                                easing.type: Easing.OutCubic
                            }
                        }

                        Rectangle {
                            anchors.centerIn: parent
                            width: 14
                            height: 1.5
                            radius: 0.75
                            color: Quiet.light ? "#1d2430" : "#eef2f7"
                        }

                        Rectangle {
                            anchors.centerIn: parent
                            width: 1.5
                            height: 14
                            radius: 0.75
                            color: Quiet.light ? "#1d2430" : "#eef2f7"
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
                                    ? Quiet.accent
                                    : (cardSlot.modelData.active ? "#88ffffff" : "#34ffffff")
                                opacity: overlay.progress
                            }

                            MouseArea {
                                id: cardMouse

                                anchors.fill: frame
                                hoverEnabled: true
                                onClicked: {
                                    const id = cardSlot.modelData.identifier;
                                    const tl = cardSlot.modelData.wayland;
                                    root.selectedKey = cardSlot.modelData.key;
                                    if (id)
                                        Hypr.act("focus", id, "");
                                    else if (tl)
                                        tl.activate();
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
                                    onClicked: {
                                        if (cardSlot.modelData.identifier)
                                            Hypr.act("close", cardSlot.modelData.identifier, "");
                                        else if (cardSlot.modelData.wayland)
                                            cardSlot.modelData.wayland.close();
                                    }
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
