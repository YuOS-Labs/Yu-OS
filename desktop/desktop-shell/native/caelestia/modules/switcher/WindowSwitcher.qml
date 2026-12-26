pragma ComponentBehavior: Bound

import QtQuick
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

    property bool active: false
    property var items: []
    property int selectedIndex: 0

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
            const locked = AppLock.isLocked(desktopId);
            const toplevel = matchWayland(w, wlList, used);
            return {
                identifier: w.identifier,
                active: w.active,
                title: `${!locked && w.title || appName}`,
                appName: appName,
                desktopId: desktopId,
                size: w.lastIpcObject?.size ?? [16, 10],
                waylandObj: locked ? null : toplevel
            };
        });
    }

    function step(delta: int): void {
        if (!active) {
            const list = snapshotWindows();
            if (list.length === 0)
                return;
            items = list;
            // The window before the one in use, or the last one used when none is.
            const next = list[0].active ? 1 : 0;
            selectedIndex = (delta >= 0 ? next : list.length - 1) % list.length;
            overlay.open();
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
        if (target && target.identifier)
            Hypr.act("focus", target.identifier, "");
    }

    function cancel(): void {
        safetyTimer.stop();
        active = false;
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

    StyledWindow {
        id: overlay

        // A quick press switches without showing anything.
        readonly property bool shown: root.active && !held.running
        property real reveal: shown ? 1 : 0
        // The pointer picks a window once it moves, not because the panel opened under it.
        property bool pointing: false
        property point pointer
        // Where every window goes: rows as wide as the screen allows, with pictures small
        // enough for all of them to fit.
        readonly property var places: {
            for (let tall = 128; ; tall -= 16) {
                const rows = [];
                for (const item of root.items) {
                    const wide = Math.round(tall * Math.max(0.75, Math.min(1.9, item.size[0] / Math.max(1, item.size[1])))) + 20;
                    const row = rows[rows.length - 1];
                    if (row && row.wide + wide <= width * 0.86)
                        row.wide += (row.cells.push(wide), wide);
                    else
                        rows.push({ wide, cells: [wide] });
                }
                const step = tall + 48;
                if (rows.length * step > height * 0.8 && tall > 48)
                    continue;
                const across = Math.max(0, ...rows.map(row => row.wide));
                const cells = [];
                rows.forEach((row, line) => {
                    let x = (across - row.wide) / 2;
                    for (const wide of row.cells) {
                        cells.push(Qt.rect(x, line * step, wide, step));
                        x += wide;
                    }
                });
                return { across, down: rows.length * step, cells };
            }
        }

        function open(): void {
            screen = Screens.screens.find(s => Hypr.monitorFor(s)?.focused)
                ?? Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
            pointing = false;
            pointer = Qt.point(-1, -1);
            held.restart();
        }

        name: "yuos-switcher"
        visible: root.active || reveal > 0
        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.exclusionMode: ExclusionMode.Ignore
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

        BackgroundEffect.blurRegion: Region {
            x: Math.round(panel.x + panel.width * (1 - panel.scale) / 2)
            y: Math.round(panel.y + panel.height * (1 - panel.scale) / 2)
            width: overlay.reveal > 0.08 ? Math.round(panel.width * panel.scale) : 0
            height: overlay.reveal > 0.08 ? Math.round(panel.height * panel.scale) : 0
            radius: panel.radius
        }

        mask: Region {
            width: overlay.shown ? overlay.width : 0
            height: overlay.shown ? overlay.height : 0
        }

        Behavior on reveal {
            NumberAnimation {
                duration: Motion.ms(overlay.shown ? 90 : 130)
                easing.type: Easing.OutCubic
            }
        }

        Timer {
            id: held

            interval: 90
        }

        Spring {
            id: grow

            target: overlay.shown ? 1 : 0
            stiffness: 520
            damping: 36
            precision: 0.002
        }

        HoverHandler {
            onPointChanged: {
                const at = point.position;
                if (overlay.pointer.x < 0)
                    overlay.pointer = at;
                else if (Math.abs(at.x - overlay.pointer.x) + Math.abs(at.y - overlay.pointer.y) > 4)
                    overlay.pointing = true;
            }
        }

        MouseArea {
            anchors.fill: parent
            onClicked: root.cancel()
        }

        Glass {
            id: panel

            anchors.centerIn: parent
            width: overlay.places.across + 2 * Quiet.panelPadding
            height: overlay.places.down + 2 * Quiet.panelPadding
            opacity: overlay.reveal
            scale: 0.94 + 0.06 * grow.value

            MouseArea {
                anchors.fill: parent
            }

            Item {
                anchors.fill: parent
                anchors.margins: Quiet.panelPadding

                Glide {
                    row: cards.count > 0 ? cards.itemAt(root.selectedIndex) : null
                    radius: Quiet.tileRadius
                    color: Qt.alpha(Quiet.accent, Quiet.light ? 0.13 : 0.3)
                    border.width: 2
                    border.color: Quiet.accent
                }

                Repeater {
                    id: cards

                    model: overlay.visible ? root.items : []

                    MouseArea {
                        id: card

                        required property var modelData
                        required property int index
                        readonly property rect place: overlay.places.cells[index] ?? Qt.rect(0, 0, 0, 0)
                        readonly property bool pointed: overlay.pointing && containsMouse
                        readonly property bool selected: index === root.selectedIndex

                        x: place.x
                        y: place.y
                        width: place.width
                        height: place.height
                        hoverEnabled: true
                        onPointedChanged: {
                            if (pointed)
                                root.selectedIndex = index;
                        }
                        onClicked: {
                            root.selectedIndex = index;
                            root.commit();
                        }

                        ClippingRectangle {
                            readonly property size shape: {
                                const [w, h] = thumb.hasContent ? [thumb.sourceSize.width, thumb.sourceSize.height] : card.modelData.size;
                                const fit = Math.min((card.width - 20) / Math.max(1, w), (card.height - 48) / Math.max(1, h));
                                return Qt.size(Math.round(w * fit), Math.round(h * fit));
                            }

                            x: Math.round((card.width - width) / 2)
                            y: 10 + Math.round((card.height - 48 - height) / 2)
                            width: shape.width
                            height: shape.height
                            radius: 8
                            color: Quiet.field
                            border.width: 1
                            border.color: Quiet.line

                            ScreencopyView {
                                id: thumb

                                anchors.fill: parent
                                captureSource: card.modelData.waylandObj
                                live: false
                                paintCursor: false
                            }

                            Image {
                                anchors.centerIn: parent
                                visible: !thumb.hasContent
                                width: 48
                                height: 48
                                sourceSize: Qt.size(96, 96)
                                source: Quiet.icon(card.modelData.desktopId)
                                fillMode: Image.PreserveAspectFit
                            }
                        }

                        Item {
                            id: title

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            anchors.margins: 10
                            height: 20

                            Image {
                                id: icon

                                x: Math.max(0, (parent.width - width - 6 - name.implicitWidth) / 2)
                                anchors.verticalCenter: parent.verticalCenter
                                width: 18
                                height: 18
                                sourceSize: Qt.size(36, 36)
                                source: Quiet.icon(card.modelData.desktopId)
                                fillMode: Image.PreserveAspectFit
                            }

                            Text {
                                id: name

                                anchors.left: icon.right
                                anchors.leftMargin: 6
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                text: card.modelData.title
                                textFormat: Text.PlainText
                                color: card.selected ? Quiet.ink : Quiet.dim
                                font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                                font.weight: Font.Medium
                                elide: Text.ElideRight

                                Behavior on color {
                                    ColorAnimation {
                                        duration: Motion.ms(110)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
