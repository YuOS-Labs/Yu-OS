pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Models
import qs.components
import qs.services
import qs.utils

Item {
    id: root

    signal dismissBackgroundMenu()

    required property ShellScreen screen

    readonly property bool hasReservedBar: !Quiet.barAutoHide
        && (Quiet.barShowAllDisplays || screen === Screens.screens[0])
    readonly property int barInset: hasReservedBar ? Quiet.barHeight : 0
    readonly property real edgeMargin: 24
    readonly property real cellWidth: 112
    readonly property real cellHeight: 128
    readonly property int columns: Math.max(1, Math.floor((width - edgeMargin * 2) / cellWidth))
    readonly property int rows: Math.max(1, Math.floor((height - edgeMargin * 2) / cellHeight))
    property string selectedPath: ""
    property real menuX: 0
    property real menuY: 0

    anchors.fill: parent
    anchors.topMargin: Quiet.barPosition === "top" ? barInset : 0
    anchors.bottomMargin: Quiet.barPosition === "bottom" ? barInset : 0
    anchors.leftMargin: Quiet.barPosition === "left" ? barInset : 0
    anchors.rightMargin: Quiet.barPosition === "right" ? barInset : 0

    function openPath(path: string): void {
        if (!Qt.openUrlExternally(Qt.resolvedUrl(path)))
            Toaster.toast(Tr.tr("Could not open this location"), path, "error");
    }

    function dismissItemMenu(): void {
        itemMenu.visible = false;
    }

    function arrangeIcons(): void {
        const entries = [];
        for (let i = 0; i < icons.count; ++i) {
            const tile = icons.itemAt(i);
            if (tile)
                entries.push({ path: tile.modelData.path });
        }
        DesktopLayout.arrange(root.screen.name, entries, root.columns, root.cellWidth, root.cellHeight);
    }

    FileSystemModel {
        id: desktopFiles
        path: `${Paths.home}/Desktop`
        watchChanges: true
    }

    Repeater {
        id: icons

        model: desktopFiles

        delegate: Item {
            id: tile

            required property int index
            required property FileSystemEntry modelData

            width: root.cellWidth
            height: root.cellHeight

            readonly property var initialPosition: DesktopLayout.position(
                root.screen.name, modelData.path, index, root.columns, root.cellWidth, root.cellHeight)

            Binding {
                target: tile
                property: "x"
                when: !pointer.drag.active
                value: Math.max(0, Math.min(Math.max(0, root.width - tile.width), tile.initialPosition.x))
            }
            Binding {
                target: tile
                property: "y"
                when: !pointer.drag.active
                value: Math.max(0, Math.min(Math.max(0, root.height - tile.height), tile.initialPosition.y))
            }

            StyledRect {
                id: tileSurface

                anchors.fill: parent
                radius: Tokens.rounding.medium
                color: pointer.containsMouse ? Qt.alpha(Quiet.selected, 0.72) : "transparent"
                border.width: pointer.containsMouse ? 1 : 0
                border.color: Quiet.floatingLine

                Image {
                    id: icon

                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.top: parent.top
                    anchors.topMargin: 8
                    width: 56
                    height: 56
                    fillMode: Image.PreserveAspectFit
                    source: {
                        const entry = tile.modelData;
                        if (entry.isImage)
                            return Qt.resolvedUrl(entry.path);
                        if (entry.isDir)
                            return Quickshell.iconPath("inode-directory");
                        return Quickshell.iconPath(entry.mimeType.replace("/", "-"), "application-x-zerosize");
                    }
                }

                StyledText {
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: icon.bottom
                    anchors.topMargin: 6
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignTop
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    color: Quiet.ink
                    text: tile.modelData.name
                    font: Tokens.font.body.small
                }

                MouseArea {
                    id: pointer

                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    hoverEnabled: true
                    property bool moved: false
                    drag.target: tile
                    drag.axis: Drag.XAndYAxis
                    drag.minimumX: 0
                    drag.maximumX: Math.max(0, root.width - tile.width)
                    drag.minimumY: 0
                    drag.maximumY: Math.max(0, root.height - tile.height)

                    onPositionChanged: {
                        if (drag.active)
                            moved = true;
                    }
                    onReleased: {
                        if (moved) {
                            moved = false;
                            let x = tile.x;
                            let y = tile.y;
                            if (DesktopLayout.alignToGrid) {
                                const col = Math.max(0, Math.min(root.columns - 1, Math.round((x - root.edgeMargin) / root.cellWidth)));
                                const row = Math.max(0, Math.min(root.rows - 1, Math.round((y - root.edgeMargin) / root.cellHeight)));
                                x = col * root.cellWidth + root.edgeMargin;
                                y = row * root.cellHeight + root.edgeMargin;
                            }
                            x = Math.max(0, Math.min(Math.max(0, root.width - tile.width), x));
                            y = Math.max(0, Math.min(Math.max(0, root.height - tile.height), y));
                            DesktopLayout.setPosition(root.screen.name, tile.modelData.path, x, y);
                        }
                    }
                    onDoubleClicked: mouse => {
                        if (mouse.button === Qt.LeftButton)
                            root.openPath(tile.modelData.path);
                    }
                    onClicked: mouse => {
                        root.dismissBackgroundMenu();
                        if (mouse.button === Qt.RightButton) {
                            root.selectedPath = tile.modelData.path;
                            const point = tile.mapToItem(root, mouse.x, mouse.y);
                            root.menuX = Math.max(8, Math.min(root.width - itemMenu.width - 8, point.x));
                            root.menuY = Math.max(8, Math.min(root.height - itemMenu.height - 8, point.y));
                            itemMenu.visible = true;
                        } else {
                            itemMenu.visible = false;
                        }
                    }
                }
            }
        }
    }

    ContextMenu {
        id: itemMenu

        readonly property string selectedDirectory: root.selectedPath ? root.selectedPath.substring(0, root.selectedPath.lastIndexOf("/")) : ""

        visible: false
        x: root.menuX
        y: root.menuY
        z: 2
        items: [
            { label: Tr.tr("Open"), icon: "open_in_new", action: "open" },
            { separator: true },
            { label: Tr.tr("Open file location"), icon: "folder_open", action: "folder" }
        ]

        onTriggered: action => {
            const path = action === "folder" ? selectedDirectory : root.selectedPath;
            visible = false;
            if (path)
                root.openPath(path);
        }
    }
}
