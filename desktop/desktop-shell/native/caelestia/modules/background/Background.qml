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
                    const leftMin = desktopIcons.anchors.leftMargin + 8;
                    const rightMax = parent.width - desktopIcons.anchors.rightMargin - contextMenu.width - 8;
                    const topMin = desktopIcons.anchors.topMargin + 8;
                    const bottomMax = parent.height - desktopIcons.anchors.bottomMargin - contextMenu.height - 8;
                    win.menuX = Math.max(leftMin, Math.min(rightMax, mouse.x));
                    win.menuY = Math.max(topMin, Math.min(bottomMax, mouse.y));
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

        ContextMenu {
            id: contextMenu

            visible: win.contextMenuOpen
            x: win.menuX
            y: win.menuY
            focus: visible
            z: 3
            Keys.onEscapePressed: win.contextMenuOpen = false
            items: [
                { label: Tr.tr("View"), icon: "grid_view", submenu: [
                    { label: Tr.tr("Auto arrange icons"), action: "auto-arrange", checked: DesktopLayout.autoArrange },
                    { label: Tr.tr("Align icons to grid"), action: "align-grid", checked: DesktopLayout.alignToGrid }
                ] },
                { label: Tr.tr("Arrange icons"), icon: "sort", action: "arrange" },
                { separator: true },
                { label: Tr.tr("Open desktop folder"), icon: "folder_open", action: "open-desktop" },
                { separator: true },
                { label: Tr.tr("Change wallpaper"), icon: "wallpaper", action: "wallpaper" }
            ]

            onTriggered: action => {
                win.contextMenuOpen = false;
                if (action === "arrange") {
                    desktopIcons.arrangeIcons();
                } else if (action === "auto-arrange") {
                    DesktopLayout.autoArrange = !DesktopLayout.autoArrange;
                } else if (action === "align-grid") {
                    DesktopLayout.alignToGrid = !DesktopLayout.alignToGrid;
                } else if (action === "open-desktop") {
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
