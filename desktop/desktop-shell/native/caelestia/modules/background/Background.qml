pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services
import qs.utils

Variants {
    model: Screens.screens.filter(s => GlobalConfig.forScreen(s.name).background.enabled)

    StyledWindow {
        id: win

        required property ShellScreen modelData
        property bool contextMenuOpen: false
        property real menuX: 0
        property real menuY: 0

        screen: modelData
        name: "background"
        WlrLayershell.exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: contentItem.Config.background.wallpaperEnabled ? WlrLayer.Background : WlrLayer.Bottom
        WlrLayershell.keyboardFocus: contextMenuOpen ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None
        color: contentItem.Config.background.wallpaperEnabled ? "black" : "transparent"
        surfaceFormat.opaque: false

        anchors.top: true
        anchors.bottom: true
        anchors.left: true
        anchors.right: true

        ShellState.ComponentRef {
            screen: win.screen
            slot: "background"
            component: win
        }

        Item {
            id: behindClock

            anchors.fill: parent

            Loader {
                id: wallpaper

                asynchronous: true

                anchors.fill: parent
                active: Config.background.wallpaperEnabled

                sourceComponent: Wallpaper {}
            }
        }

        Loader {
            id: clockLoader

            asynchronous: true
            active: Config.background.desktopClock.enabled

            anchors.margins: Tokens.padding.extraLargeIncreased
            anchors.leftMargin: Tokens.padding.extraLargeIncreased + Tokens.sizes.bar.innerWidth + Math.max(Tokens.padding.small, Config.border.thickness)

            state: Config.background.desktopClock.position
            states: [
                State {
                    name: "top-left"

                    AnchorChanges {
                        target: clockLoader
                        anchors.top: parent.top
                        anchors.left: parent.left
                    }
                },
                State {
                    name: "top-center"

                    AnchorChanges {
                        target: clockLoader
                        anchors.top: parent.top
                        anchors.horizontalCenter: parent.horizontalCenter
                    }
                },
                State {
                    name: "top-right"

                    AnchorChanges {
                        target: clockLoader
                        anchors.top: parent.top
                        anchors.right: parent.right
                    }
                },
                State {
                    name: "middle-left"

                    AnchorChanges {
                        target: clockLoader
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.left: parent.left
                    }
                },
                State {
                    name: "middle-center"

                    AnchorChanges {
                        target: clockLoader
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.horizontalCenter: parent.horizontalCenter
                    }
                },
                State {
                    name: "middle-right"

                    AnchorChanges {
                        target: clockLoader
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.right: parent.right
                    }
                },
                State {
                    name: "bottom-left"

                    AnchorChanges {
                        target: clockLoader
                        anchors.bottom: parent.bottom
                        anchors.left: parent.left
                    }
                },
                State {
                    name: "bottom-center"

                    AnchorChanges {
                        target: clockLoader
                        anchors.bottom: parent.bottom
                        anchors.horizontalCenter: parent.horizontalCenter
                    }
                },
                State {
                    name: "bottom-right"

                    AnchorChanges {
                        target: clockLoader
                        anchors.bottom: parent.bottom
                        anchors.right: parent.right
                    }
                }
            ]

            transitions: Transition {
                AnchorAnim {}
            }

            sourceComponent: DesktopClock {
                wallpaper: behindClock
                absX: clockLoader.x
                absY: clockLoader.y
            }
        }

        Connections {
            target: Wallpapers
            function onActiveWorkspaceIdChanged(): void {
                win.contextMenuOpen = false;
            }
        }

        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.RightButton
            z: 1
            onPressed: mouse => {
                if (mouse.button === Qt.RightButton) {
                    desktopIcons.dismissItemMenu();
                    win.menuX = Math.max(8, Math.min(parent.width - contextMenu.width - 8, mouse.x));
                    win.menuY = Math.max(8, Math.min(parent.height - contextMenu.height - 8, mouse.y));
                    win.contextMenuOpen = true;
                    contextMenu.forceActiveFocus();
                } else {
                    win.contextMenuOpen = false;
                    desktopIcons.dismissItemMenu();
                }
            }
        }

        DesktopIcons {
            id: desktopIcons

            screen: win.screen
            z: 2
            onDismissBackgroundMenu: win.contextMenuOpen = false
        }

        Rectangle {
            id: contextMenu

            visible: win.contextMenuOpen
            x: win.menuX
            y: win.menuY
            width: 224
            height: menuColumn.implicitHeight + 10
            radius: 10
            color: Quiet.panel
            border.width: 1
            border.color: Quiet.floatingLine
            focus: visible
            z: 3
            Keys.onEscapePressed: win.contextMenuOpen = false

            Column {
                id: menuColumn

                anchors.fill: parent
                anchors.margins: 5
                spacing: 1

                Repeater {
                    model: [
                        { label: Tr.tr("Arrange Icons"), action: "arrange", checked: false },
                        { label: Tr.tr("Auto Arrange"), action: "auto-arrange", checked: DesktopLayout.autoArrange },
                        { label: Tr.tr("Align to Grid"), action: "align-grid", checked: DesktopLayout.alignToGrid },
                        { label: Tr.tr("Open Desktop Folder"), action: "open-desktop", checked: false },
                        { label: Tr.tr("Change Wallpaper..."), action: "wallpaper", checked: false }
                    ]

                    delegate: Rectangle {
                        required property var modelData

                        width: contextMenu.width - 12
                        height: 32
                        radius: 6
                        color: menuMouse.containsMouse ? Quiet.selected : "transparent"

                        MaterialIcon {
                            anchors.left: parent.left
                            anchors.leftMargin: 8
                            anchors.verticalCenter: parent.verticalCenter
                            visible: modelData.checked
                            text: "check"
                            color: Quiet.ink
                            fontStyle: Tokens.font.icon.small
                        }

                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: parent.left
                            anchors.leftMargin: modelData.checked ? 30 : 10
                            anchors.right: parent.right
                            anchors.rightMargin: 10
                            text: modelData.label
                            color: Quiet.ink
                            font.pixelSize: 13
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        MouseArea {
                            id: menuMouse

                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                win.contextMenuOpen = false;
                                if (modelData.action === "arrange") {
                                    desktopIcons.arrangeIcons();
                                } else if (modelData.action === "auto-arrange") {
                                    DesktopLayout.autoArrange = !DesktopLayout.autoArrange;
                                } else if (modelData.action === "align-grid") {
                                    DesktopLayout.alignToGrid = !DesktopLayout.alignToGrid;
                                } else if (modelData.action === "open-desktop") {
                                    if (!Qt.openUrlExternally(Qt.resolvedUrl(`${Paths.home}/Desktop`)))
                                        Toaster.toast(Tr.tr("Could not open this location"), `${Paths.home}/Desktop`, "error");
                                } else {
                                    Quickshell.execDetached([
                                        "/usr/lib/yuos/apps/yuos-settings/bin/yuos-settings",
                                        "--gui",
                                        "wallpaper"
                                    ]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
