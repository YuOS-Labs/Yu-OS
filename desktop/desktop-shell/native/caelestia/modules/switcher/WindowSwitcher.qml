pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components.containers
import qs.services

Scope {
    id: root

    property bool active: false
    property var items: []
    property int selectedIndex: 0

    readonly property var targetScreen: {
        for (const s of Screens.screens)
            if (Hypr.monitorFor(s)?.focused)
                return s;
        return Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    function matchWayland(win, wlList, usedSet): var {
        const cls = `${win?.lastIpcObject?.class ?? ""}`.trim().toLowerCase();
        const title = `${win?.title ?? ""}`.trim();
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

    function snapshotWindows(): var {
        const raw = (Hypr.desktop?.windows ?? []).filter(w => !Hypr.isToplevelIgnored(w));
        if (raw.length === 0)
            return [];
        const activeList = raw.filter(w => w.active);
        const others = raw.filter(w => !w.active);
        const ordered = activeList.concat(others);
        const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values)
            ? ToplevelManager.toplevels.values
            : [];
        const used = new Set();
        return ordered.map(w => {
            const cls = `${w.lastIpcObject?.class ?? ""}`;
            const desktopId = Quiet.dockId(cls) || cls;
            const appName = Quiet.title(desktopId) || cls || Tr.tr("Window");
            return {
                identifier: w.identifier,
                title: `${w.title || appName}`,
                appName: appName,
                desktopId: desktopId,
                waylandObj: matchWayland(w, wlList, used)
            };
        });
    }

    function step(delta: int): void {
        if (!active) {
            const list = snapshotWindows();
            if (list.length === 0)
                return;
            items = list;
            selectedIndex = list.length > 1
                ? ((delta >= 0 ? 1 : list.length - 1) % list.length)
                : 0;
            active = true;
        } else if (items.length > 0) {
            selectedIndex = (selectedIndex + delta + items.length) % items.length;
        }
        safetyTimer.restart();
    }

    function commit(): void {
        safetyTimer.stop();
        if (!active)
            return;
        const target = items[selectedIndex] ?? null;
        active = false;
        items = [];
        selectedIndex = 0;
        if (target && target.identifier)
            Hypr.act("focus", target.identifier, "");
    }

    function cancel(): void {
        safetyTimer.stop();
        active = false;
        items = [];
        selectedIndex = 0;
    }

    Timer {
        id: safetyTimer
        interval: 12000
        repeat: false
        onTriggered: root.commit()
    }

    IpcHandler {
        target: "switcher"

        function next(): void {
            root.step(1);
        }

        function prev(): void {
            root.step(-1);
        }

        function commit(): void {
            root.commit();
        }

        function cancel(): void {
            root.cancel();
        }
    }

    Variants {
        model: root.active && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isLight: Quiet.light
            readonly property color ink: Quiet.ink
            readonly property color dim: Quiet.dim
            readonly property color glassBg: isLight
                ? Qt.rgba(0.972, 0.975, 0.984, 0.88)
                : Qt.rgba(0.115, 0.125, 0.155, 0.88)
            readonly property color borderCol: isLight
                ? Qt.rgba(0, 0, 0, 0.10)
                : Qt.rgba(1, 1, 1, 0.16)
            readonly property color cardIdle: isLight
                ? Qt.rgba(0, 0, 0, 0.04)
                : Qt.rgba(1, 1, 1, 0.06)
            readonly property color cardSelected: isLight
                ? Qt.rgba(0, 0.36, 0.996, 0.12)
                : Qt.rgba(0, 0.36, 0.996, 0.22)

            readonly property int maxVisible: Math.min(root.items.length, Math.max(1, Math.floor((modelData.width * 0.84) / 216)))
            readonly property int panelW: Math.min(modelData.width * 0.88, maxVisible * 216 + 32)

            screen: modelData
            name: "yuos-switcher"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

            BackgroundEffect.blurRegion: Region {
                item: panel
                radius: panel.radius
            }

            MouseArea {
                anchors.fill: parent
                onClicked: root.cancel()
            }

            Rectangle {
                id: panel

                anchors.centerIn: parent
                width: overlay.panelW
                height: 204
                radius: 20
                color: overlay.glassBg
                border.width: 1
                border.color: overlay.borderCol

                MouseArea {
                    anchors.fill: parent
                    onClicked: {}
                }

                ListView {
                    id: listView

                    anchors.fill: parent
                    anchors.margins: 16
                    orientation: ListView.Horizontal
                    spacing: 12
                    clip: true
                    interactive: contentWidth > width
                    model: root.items
                    currentIndex: root.selectedIndex
                    highlightMoveDuration: 110

                    onCurrentIndexChanged: {
                        if (currentIndex >= 0)
                            positionViewAtIndex(currentIndex, ListView.Contain);
                    }

                    delegate: Rectangle {
                        id: card

                        required property var modelData
                        required property int index

                        readonly property bool selected: index === root.selectedIndex

                        width: 204
                        height: 172
                        radius: 14
                        color: selected ? overlay.cardSelected : overlay.cardIdle
                        border.width: selected ? 2 : 1
                        border.color: selected ? Quiet.accent : overlay.borderCol

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 6

                            ClippingRectangle {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                radius: 9
                                antialiasing: true
                                color: thumb.hasContent
                                    ? "transparent"
                                    : (overlay.isLight ? Qt.rgba(0, 0, 0, 0.06) : Qt.rgba(0, 0, 0, 0.35))

                                ScreencopyView {
                                    id: thumb

                                    anchors.fill: parent
                                    captureSource: overlay.visible ? card.modelData.waylandObj : null
                                    live: false
                                    paintCursor: false
                                    constraintSize: Qt.size(376, 240)
                                    visible: hasContent
                                }

                                Image {
                                    anchors.centerIn: parent
                                    width: 48
                                    height: 48
                                    sourceSize: Qt.size(48, 48)
                                    source: Quiet.icon(card.modelData.desktopId)
                                    fillMode: Image.PreserveAspectFit
                                    visible: !thumb.hasContent
                                }
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 6

                                Image {
                                    Layout.preferredWidth: 16
                                    Layout.preferredHeight: 16
                                    sourceSize: Qt.size(16, 16)
                                    source: Quiet.icon(card.modelData.desktopId)
                                    fillMode: Image.PreserveAspectFit
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: card.modelData.title
                                    color: overlay.ink
                                    font.family: "Inter"
                                    font.pixelSize: 12
                                    font.weight: card.selected ? Font.DemiBold : Font.Normal
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                }
                            }
                        }

                        MouseArea {
                            anchors.fill: parent
                            hoverEnabled: true
                            onEntered: root.selectedIndex = card.index
                            onClicked: {
                                root.selectedIndex = card.index;
                                root.commit();
                            }
                        }
                    }
                }
            }
        }
    }
}
