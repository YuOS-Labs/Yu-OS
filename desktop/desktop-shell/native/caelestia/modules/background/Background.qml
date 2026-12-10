pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Variants {
    model: Screens.screens.filter(s => GlobalConfig.forScreen(s.name).background.enabled)

    StyledWindow {
        id: win

        required property ShellScreen modelData
        property bool contextMenuOpen: false
        property real menuX: 0
        property real menuY: 0
        property bool widgetsEditing: false

        screen: modelData
        name: "background"
        WlrLayershell.exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: contentItem.Config.background.wallpaperEnabled ? WlrLayer.Background : WlrLayer.Bottom
        WlrLayershell.keyboardFocus: contextMenuOpen || widgetCanvas.galleryVisible
            ? WlrKeyboardFocus.OnDemand
            : WlrKeyboardFocus.None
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

                sourceComponent: Wallpaper {
                    audible: win.modelData === Screens.screens[0]
                }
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
            onPressed: mouse => {
                if (mouse.button === Qt.RightButton) {
                    win.menuX = Math.max(8, Math.min(parent.width - contextMenu.width - 8, mouse.x));
                    win.menuY = Math.max(8, Math.min(parent.height - contextMenu.height - 8, mouse.y));
                    win.contextMenuOpen = true;
                    contextMenu.forceActiveFocus();
                } else if (win.contextMenuOpen) {
                    win.contextMenuOpen = false;
                } else if (widgetCanvas.galleryVisible) {
                    widgetCanvas.galleryVisible = false;
                }
            }
        }

        WidgetCanvas {
            id: widgetCanvas

            anchors.fill: parent
            screen: win.screen
            editing: win.widgetsEditing
        }

        Rectangle {
            id: contextMenu

            visible: win.contextMenuOpen
            x: win.menuX
            y: win.menuY
            width: 208
            height: menuActions.implicitHeight + 10
            radius: 10
            color: Quiet.panel
            border.width: 1
            border.color: Quiet.floatingLine
            focus: visible
            Keys.onEscapePressed: win.contextMenuOpen = false

            Column {
                id: menuActions

                anchors.fill: parent
                anchors.margins: 5
                spacing: 2

                Rectangle {
                    width: parent.width
                    implicitHeight: 32
                    radius: 6
                    color: addWidgetsMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        text: Tr.tr("Add Widgets...")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        verticalAlignment: Text.AlignVCenter
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: addWidgetsMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            win.contextMenuOpen = false;
                            widgetCanvas.galleryVisible = true;
                            widgetCanvas.forceActiveFocus();
                        }
                    }
                }

                Rectangle {
                    width: parent.width
                    implicitHeight: 32
                    radius: 6
                    color: editWidgetsMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        text: win.widgetsEditing ? Tr.tr("Done Editing") : Tr.tr("Edit Widgets")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        verticalAlignment: Text.AlignVCenter
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: editWidgetsMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            win.widgetsEditing = !win.widgetsEditing;
                            win.contextMenuOpen = false;
                        }
                    }
                }

                Rectangle {
                    width: parent.width
                    implicitHeight: 32
                    radius: 6
                    color: changeWallMouse.containsMouse ? Quiet.selected : "transparent"

                    Text {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        text: Tr.tr("Change Wallpaper...")
                        color: Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        verticalAlignment: Text.AlignVCenter
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: changeWallMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            win.contextMenuOpen = false;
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
