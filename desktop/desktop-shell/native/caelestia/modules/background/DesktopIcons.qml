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

    readonly property real cellWidth: 112
    readonly property real cellHeight: 128
    readonly property int columns: Math.max(1, Math.floor((width - 48) / cellWidth))
    property string selectedPath: ""
    property real menuX: 0
    property real menuY: 0

    anchors.fill: parent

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
            x: Math.max(0, Math.min(root.width - width, initialPosition.x))
            y: Math.max(0, Math.min(root.height - height, initialPosition.y))
            onInitialPositionChanged: {
                x = Math.max(0, Math.min(root.width - width, initialPosition.x));
                y = Math.max(0, Math.min(root.height - height, initialPosition.y));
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
                    drag.maximumX: root.width - tile.width
                    drag.minimumY: 0
                    drag.maximumY: root.height - tile.height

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
                                x = Math.round((x - 24) / root.cellWidth) * root.cellWidth + 24;
                                y = Math.round((y - 24) / root.cellHeight) * root.cellHeight + 24;
                            }
                            x = Math.max(0, Math.min(root.width - tile.width, x));
                            y = Math.max(0, Math.min(root.height - tile.height, y));
                            tile.x = x;
                            tile.y = y;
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

    Rectangle {
        id: itemMenu

        readonly property string selectedDirectory: root.selectedPath ? root.selectedPath.substring(0, root.selectedPath.lastIndexOf("/")) : ""

        visible: false
        x: root.menuX
        y: root.menuY
        width: 184
        height: 82
        radius: 10
        color: Quiet.panel
        border.width: 1
        border.color: Quiet.floatingLine
        z: 2

        Column {
            anchors.fill: parent
            anchors.margins: 5

            Repeater {
                model: [
                    { label: Tr.tr("Open"), action: "open" },
                    { label: Tr.tr("Open Containing Folder"), action: "folder" }
                ]

                delegate: Rectangle {
                    required property var modelData

                    width: itemMenu.width - 12
                    height: 35
                    radius: 6
                    color: actionMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        verticalAlignment: Text.AlignVCenter
                        text: modelData.label
                        color: Quiet.ink
                        font.pixelSize: 13
                    }

                    MouseArea {
                        id: actionMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            const path = modelData.action === "folder" ? itemMenu.selectedDirectory : root.selectedPath;
                            itemMenu.visible = false;
                            if (path)
                                root.openPath(path);
                        }
                    }
                }
            }
        }
    }
}
