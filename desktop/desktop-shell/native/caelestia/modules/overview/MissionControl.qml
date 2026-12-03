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

    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`

    function open(): void {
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
                const ids = [1, 2, 3, 4, 5];
                if (activeWsId > 5 && !ids.includes(activeWsId))
                    ids.push(activeWsId);
                return ids;
            }
            readonly property real labelOpacity: Math.max(0, Math.min(1, (progress - 0.52) / 0.48))

            function buildCards(): void {
                const wsWins = Hypr.toplevelsForWs(overlay.activeWsId);
                const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values)
                    ? ToplevelManager.toplevels.values
                    : [];
                const used = new Set();

                function matchWayland(win) {
                    const cls = `${win.lastIpcObject?.class ?? ""}`.trim().toLowerCase();
                    const title = `${win.title ?? ""}`.trim();
                    for (let i = 0; i < wlList.length; ++i) {
                        if (used.has(i))
                            continue;
                        const tl = wlList[i];
                        const appId = `${tl.appId ?? ""}`.trim().toLowerCase();
                        const tlTitle = `${tl.title ?? ""}`.trim();
                        if (title && tlTitle === title && (!cls || appId === cls || Quiet.dockId(appId) === Quiet.dockId(cls))) {
                            used.add(i);
                            return tl;
                        }
                    }
                    for (let i = 0; i < wlList.length; ++i) {
                        if (used.has(i))
                            continue;
                        const tl = wlList[i];
                        const appId = `${tl.appId ?? ""}`.trim().toLowerCase();
                        if (cls && (appId === cls || Quiet.dockId(appId) === Quiet.dockId(cls))) {
                            used.add(i);
                            return tl;
                        }
                    }
                    return null;
                }

                snapshotWsId = overlay.activeWsId;
                snapshotWinCount = wsWins.length;

                const n = wsWins.length;
                if (n === 0) {
                    snapshotCards = [];
                    return;
                }

                const screenW = Math.max(640, overlay.width > 0 ? overlay.width : overlay.screen.width);
                const screenH = Math.max(400, overlay.height > 0 ? overlay.height : overlay.screen.height);
                const stageX = 56;
                const stageY = 84;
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
                        wayland: matchWayland(win),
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
                    snapshotWsId = -1;
                    snapshotWinCount = -1;
                    root.selectedKey = "";
                }
            }

            onActiveWsIdChanged: {
                if (overlay.visible && overlay.activeWsId !== overlay.snapshotWsId)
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

                Row {
                    id: spacesBar

                    y: Math.round(-44 + 72 * overlay.progress)
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 10
                    opacity: Math.min(1, overlay.progress * 1.45)
                    z: 2000

                    Repeater {
                        model: overlay.workspaceIds

                        delegate: Rectangle {
                            id: spacePill

                            required property int modelData
                            readonly property bool isActive: overlay.activeWsId === modelData
                            readonly property bool occupied: Hypr.toplevelsForWs(modelData).length > 0

                            width: 56
                            height: 28
                            radius: 14
                            color: isActive
                                ? Quiet.accent
                                : (spaceMouse.containsMouse ? "#38ffffff" : "#22ffffff")
                            border.width: 1
                            border.color: isActive ? "#66ffffff" : "#28ffffff"

                            Row {
                                anchors.centerIn: parent
                                spacing: 5

                                Text {
                                    text: String(spacePill.modelData)
                                    color: "#f5f7fa"
                                    font.pixelSize: 12
                                    font.weight: spacePill.isActive ? Font.DemiBold : Font.Medium
                                    anchors.verticalCenter: parent.verticalCenter
                                }

                                Rectangle {
                                    visible: spacePill.occupied && !spacePill.isActive
                                    width: 5
                                    height: 5
                                    radius: 2.5
                                    color: "#d0d7e2"
                                    anchors.verticalCenter: parent.verticalCenter
                                }
                            }

                            MouseArea {
                                id: spaceMouse

                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: Hypr.focusWorkspace(spacePill.modelData)
                            }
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
