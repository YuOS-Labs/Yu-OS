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
                        widgetCanvas.forceActiveFocus();
                    }
                }

                target: root
            }

            StyledWindow {
                id: win

                property bool contextMenuOpen: false
                // The login screen's picture stays behind until the wallpaper is ready.
                property bool shown: false
                property real menuX: 0
                property real menuY: 0

                screen: screenScope.modelData
                name: "background"
                WlrLayershell.exclusionMode: ExclusionMode.Ignore
                WlrLayershell.layer: contentItem.Config.background.wallpaperEnabled ? WlrLayer.Background : WlrLayer.Bottom
                WlrLayershell.keyboardFocus: contextMenuOpen
                    ? WlrKeyboardFocus.OnDemand
                    : WlrKeyboardFocus.None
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
                        win.contextMenuOpen = false;
                    }

                    target: Wallpapers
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
                        }
                    }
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
                                text: widgetCanvas.editing ? Tr.tr("Done Editing") : Tr.tr("Edit Widgets")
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
                                    widgetCanvas.editing = !widgetCanvas.editing;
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
                                        "/usr/libexec/yuos-app-launch",
                                        "--",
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

            StyledWindow {
                id: widgetsWin

                property bool restacking: false
                property string hyprSock2Path: ""
                readonly property bool overlayActive: widgetCanvas.galleryVisible || widgetCanvas.menuOpen || widgetCanvas.customizing
                readonly property bool modal: overlayActive || widgetCanvas.editing || widgetCanvas.dragging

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
                WlrLayershell.layer: overlayActive
                    ? WlrLayer.Overlay
                    : (restacking ? WlrLayer.Top : WlrLayer.Bottom)
                WlrLayershell.keyboardFocus: (overlayActive || widgetCanvas.editing)
                    ? WlrKeyboardFocus.OnDemand
                    : WlrKeyboardFocus.None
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
                        if (!widgetsWin.overlayActive) {
                            widgetsWin.restacking = true;
                            restackEndTimer.restart();
                        }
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
                    onPressed: {
                        if (widgetCanvas.menuOpen)
                            widgetCanvas.closeContextMenu();
                        else if (widgetCanvas.customizing)
                            widgetCanvas.customizeId = "";
                        else if (widgetCanvas.galleryVisible)
                            widgetCanvas.galleryVisible = false;
                        else
                            widgetCanvas.editing = false;
                    }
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
