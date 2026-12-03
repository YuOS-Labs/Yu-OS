pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Hyprland
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false

    function open(): void {
        Quiet.refreshRuntimeIcons();
        active = true;
    }

    function close(): void {
        active = false;
    }

    function toggle(): void {
        active = !active;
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

        function isOpen(): bool {
            return root.active;
        }
    }

    Variants {
        model: Screens.screens

        StyledWindow {
            id: overlay

            required property ShellScreen modelData
            property real reveal: root.active ? 1 : 0

            screen: modelData
            name: "yuos-mission-control"
            visible: root.active || reveal > 0.01
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: root.active ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

            Behavior on reveal {
                NumberAnimation {
                    duration: 180
                    easing.type: Easing.OutCubic
                }
            }

            onVisibleChanged: {
                if (root.active)
                    keyCatcher.forceActiveFocus();
            }

            Connections {
                target: root
                function onActiveChanged(): void {
                    if (root.active)
                        keyCatcher.forceActiveFocus();
                }
            }

            HyprlandFocusGrab {
                active: root.active
                windows: [overlay]
                onCleared: root.close()
            }

            readonly property int activeWsId: Hypr.activeWsId
            readonly property var workspaceIds: {
                const ids = [1, 2, 3, 4, 5];
                if (activeWsId > 5 && !ids.includes(activeWsId))
                    ids.push(activeWsId);
                return ids;
            }

            readonly property var cards: {
                if (!overlay.visible)
                    return [];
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

                const n = wsWins.length;
                if (n === 0)
                    return [];

                const areaW = Math.max(320, gridStage.width);
                const areaH = Math.max(200, gridStage.height);
                const cols = n <= 1 ? 1 : (n <= 2 ? 2 : (n <= 4 ? 2 : (n <= 6 ? 3 : (n <= 9 ? 3 : Math.ceil(Math.sqrt(n))))));
                const rows = Math.ceil(n / cols);
                const gap = 24;
                const footerH = 30;
                const pad = 12;

                const rawCellW = (areaW - gap * (cols - 1)) / cols;
                const rawCellH = (areaH - gap * (rows - 1)) / rows;
                const cellW = n === 1 ? Math.min(rawCellW, areaW * 0.68) : rawCellW;
                const cellH = n === 1 ? Math.min(rawCellH, areaH * 0.72) : rawCellH;

                const totalH = rows * cellH + (rows - 1) * gap;
                const originY = Math.max(0, (areaH - totalH) / 2);

                const result = [];
                for (let idx = 0; idx < n; ++idx) {
                    const win = wsWins[idx];
                    const row = Math.floor(idx / cols);
                    const col = idx % cols;
                    const rowCount = row === rows - 1 ? (n - row * cols) : cols;
                    const rowW = rowCount * cellW + (rowCount - 1) * gap;
                    const rowOriginX = Math.max(0, (areaW - rowW) / 2);

                    const sz = win.lastIpcObject?.size ?? [1280, 800];
                    const aspect = (sz[0] > 0 && sz[1] > 0) ? (sz[0] / sz[1]) : 1.5;
                    const maxPW = Math.max(80, cellW - pad * 2);
                    const maxPH = Math.max(60, cellH - footerH - pad * 2);
                    let pw = maxPW;
                    let ph = pw / aspect;
                    if (ph > maxPH) {
                        ph = maxPH;
                        pw = ph * aspect;
                    }

                    const cardW = Math.round(pw + pad * 2);
                    const cardH = Math.round(ph + footerH + pad * 2);
                    const cx = Math.round(rowOriginX + col * (cellW + gap) + (cellW - cardW) / 2);
                    const cy = Math.round(originY + row * (cellH + gap) + (cellH - cardH) / 2);
                    const desktopId = Quiet.dockId(win.lastIpcObject?.class ?? "") || (win.lastIpcObject?.class ?? "");

                    result.push({
                        identifier: win.identifier,
                        title: win.title || Quiet.title(desktopId),
                        desktopId,
                        active: !!win.active,
                        wayland: matchWayland(win),
                        x: cx,
                        y: cy,
                        width: cardW,
                        height: cardH,
                        previewW: Math.round(pw),
                        previewH: Math.round(ph)
                    });
                }
                return result;
            }

            Item {
                id: keyCatcher

                anchors.fill: parent
                focus: true
                Keys.onEscapePressed: root.close()

                Rectangle {
                    anchors.fill: parent
                    color: Quiet.light ? "#b80d1117" : "#cc090c12"
                    opacity: overlay.reveal

                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.close()
                    }
                }

                // Top Spaces strip
                Row {
                    id: spacesBar

                    anchors.top: parent.top
                    anchors.topMargin: 28
                    anchors.horizontalCenter: parent.horizontalCenter
                    spacing: 10
                    opacity: overlay.reveal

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

                // Scaled windows stage
                Item {
                    id: gridStage

                    anchors.top: spacesBar.bottom
                    anchors.topMargin: 28
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 64
                    anchors.left: parent.left
                    anchors.leftMargin: 48
                    anchors.right: parent.right
                    anchors.rightMargin: 48
                    opacity: overlay.reveal
                    scale: 0.94 + 0.06 * overlay.reveal

                    Repeater {
                        model: overlay.cards

                        delegate: Item {
                            id: cardSlot

                            required property var modelData
                            property bool hovered: cardMouse.containsMouse || closeMouse.containsMouse

                            x: modelData.x
                            y: modelData.y
                            width: modelData.width
                            height: modelData.height
                            scale: hovered ? 1.025 : 1.0

                            Behavior on scale {
                                NumberAnimation {
                                    duration: 120
                                    easing.type: Easing.OutCubic
                                }
                            }

                            Rectangle {
                                id: frame

                                anchors.top: parent.top
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: cardSlot.modelData.previewW + 12
                                height: cardSlot.modelData.previewH + 12
                                radius: 12
                                color: "#1c2028"
                                border.width: cardSlot.hovered ? 2 : (cardSlot.modelData.active ? 1.5 : 1)
                                border.color: cardSlot.hovered
                                    ? Quiet.accent
                                    : (cardSlot.modelData.active ? "#80ffffff" : "#2effffff")

                                Rectangle {
                                    anchors.centerIn: parent
                                    width: cardSlot.modelData.previewW
                                    height: cardSlot.modelData.previewH
                                    radius: 8
                                    color: "#12151c"
                                    clip: true

                                    ScreencopyView {
                                        id: livePreview

                                        anchors.centerIn: parent
                                        captureSource: overlay.visible ? cardSlot.modelData.wayland : null
                                        live: overlay.visible
                                        paintCursor: false
                                        constraintSize: Qt.size(cardSlot.modelData.previewW, cardSlot.modelData.previewH)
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

                                MouseArea {
                                    id: cardMouse

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    onClicked: {
                                        const id = cardSlot.modelData.identifier;
                                        const tl = cardSlot.modelData.wayland;
                                        root.close();
                                        if (id)
                                            Hypr.act("focus", id, "");
                                        else if (tl)
                                            tl.activate();
                                    }
                                }

                                Rectangle {
                                    visible: cardSlot.hovered
                                    anchors.top: parent.top
                                    anchors.right: parent.right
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
                            }

                            Row {
                                anchors.top: frame.bottom
                                anchors.topMargin: 8
                                anchors.horizontalCenter: parent.horizontalCenter
                                spacing: 6
                                width: Math.min(implicitWidth, cardSlot.width - 8)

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
                                    width: Math.min(implicitWidth, cardSlot.width - 34)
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
