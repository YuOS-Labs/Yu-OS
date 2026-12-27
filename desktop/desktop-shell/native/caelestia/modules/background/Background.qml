pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    readonly property var screens: Screens.screens.filter(s => GlobalConfig.forScreen(s.name).background.enabled)

    signal widgetsRequested(string screen, bool editing)

    function requestWidgets(screen: string, editing: bool): void {
        const target = screens.some(s => s.name === screen) ? screen : (screens[0]?.name ?? "");
        if (target)
            widgetsRequested(target, editing);
    }

    Connections {
        target: ShellState
        function onWidgetGalleryRequested(source: string): void {
            root.requestWidgets("", false);
        }
    }

    IpcHandler {
        function add(screen: string): void {
            root.requestWidgets(screen, false);
        }

        function edit(screen: string): void {
            root.requestWidgets(screen, true);
        }

        target: "widgets"
    }

    Variants {
        model: root.screens

        Scope {
            id: screenScope

            required property ShellScreen modelData

            Connections {
                function onWidgetsRequested(screen: string, editing: bool): void {
                    if (screen !== screenScope.modelData.name)
                        return;
                    if (editing) {
                        widgetCanvas.galleryVisible = false;
                        widgetCanvas.editing = true;
                    } else {
                        widgetCanvas.galleryVisible = true;
                    }
                }

                target: root
            }

            StyledWindow {
                id: win

                // The login screen's picture stays behind until the wallpaper is ready.
                property bool shown: false

                screen: screenScope.modelData
                name: "background"
                WlrLayershell.exclusionMode: ExclusionMode.Ignore
                WlrLayershell.layer: contentItem.Config.background.wallpaperEnabled ? WlrLayer.Background : WlrLayer.Bottom
                WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
                color: contentItem.Config.background.wallpaperEnabled && wallpaper.opacity === 1 ? "black" : "transparent"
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
                        opacity: win.shown ? 1 : 0

                        sourceComponent: Wallpaper {
                            display: screenScope.modelData.name
                            onReadyChanged: {
                                if (ready)
                                    win.shown = true;
                            }
                        }

                        Behavior on opacity {
                            NumberAnimation {
                                duration: Motion.ms(500)
                                easing.type: Easing.OutCubic
                            }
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
                    function onActiveWorkspaceIdChanged(): void {
                        desktopMenu.close();
                    }

                    target: Wallpapers
                }

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.RightButton
                    onPressed: mouse => desktopMenu.open(mouse.x, mouse.y)
                }
            }

            PointerMenu {
                id: desktopMenu

                screen: screenScope.modelData

                MenuRow {
                    label: Tr.tr("Add Widgets...")
                    highlight: desktopMenu.highlight
                    onClicked: {
                        desktopMenu.close();
                        widgetCanvas.galleryVisible = true;
                    }
                }
                MenuRow {
                    label: widgetCanvas.editing ? Tr.tr("Done Editing") : Tr.tr("Edit Widgets")
                    highlight: desktopMenu.highlight
                    onClicked: {
                        desktopMenu.close();
                        widgetCanvas.editing = !widgetCanvas.editing;
                    }
                }
                MenuRow {
                    label: Tr.tr("Change Wallpaper...")
                    highlight: desktopMenu.highlight
                    onClicked: {
                        desktopMenu.close();
                        Quiet.openSettings("wallpaper");
                    }
                }
            }

            StyledWindow {
                id: widgetsWin

                property bool restacking: false
                property string hyprSock2Path: ""
                readonly property bool modal: widgetCanvas.editing || widgetCanvas.dragging

                function scheduleRestack(): void {
                    restackStartTimer.restart();
                }

                Component.onCompleted: {
                    const sig = Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE");
                    const rt = Quickshell.env("XDG_RUNTIME_DIR");
                    if (sig && rt)
                        hyprSock2Path = `${rt}/hypr/${sig}/.socket2.sock`;
                    restackStartTimer.restart();
                }

                screen: screenScope.modelData
                name: "yuos-widgets"
                WlrLayershell.exclusionMode: ExclusionMode.Ignore
                WlrLayershell.layer: restacking ? WlrLayer.Top : WlrLayer.Bottom
                WlrLayershell.keyboardFocus: widgetCanvas.editing ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None
                surfaceFormat.opaque: false

                anchors.top: true
                anchors.bottom: true
                anchors.left: true
                anchors.right: true
                // Only widget cards take input until a modal or drag interaction is active.
                mask: Region {
                    width: widgetsWin.modal ? widgetsWin.width : 0
                    height: widgetsWin.modal ? widgetsWin.height : 0
                    regions: cardRegions.instances
                }

                Timer {
                    id: restackStartTimer

                    interval: 120
                    onTriggered: {
                        widgetsWin.restacking = true;
                        restackEndTimer.restart();
                    }
                }

                Timer {
                    id: restackEndTimer

                    interval: 24
                    onTriggered: widgetsWin.restacking = false
                }

                Socket {
                    path: widgetsWin.hyprSock2Path
                    connected: widgetsWin.hyprSock2Path !== ""
                    parser: SplitParser {
                        onRead: line => {
                            if (line && line.startsWith("openlayer>>yuos-files-applet"))
                                widgetsWin.scheduleRestack();
                        }
                    }
                }

                Variants {
                    id: cardRegions

                    model: widgetsWin.modal ? [] : widgetCanvas.widgets

                    Region {
                        required property var modelData
                        readonly property var rect: widgetCanvas.cardRect(modelData)

                        x: Math.max(0, rect.x - 6)
                        y: Math.max(0, rect.y - 6)
                        width: rect.width + 12
                        height: rect.height + 12
                        radius: 24
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: widgetsWin.modal && !widgetCanvas.dragging
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    onPressed: widgetCanvas.editing = false
                }

                WidgetCanvas {
                    id: widgetCanvas

                    anchors.fill: parent
                    screen: widgetsWin.screen
                }
            }
        }
    }
}
