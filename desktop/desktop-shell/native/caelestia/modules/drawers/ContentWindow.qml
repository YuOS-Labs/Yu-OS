pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Shapes
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

StyledWindow {
    id: root

    required property StyledWindow topBar
    property var menu: null
    readonly property alias interactionWrapper: panels
    readonly property ScreenState screenState: ShellState.forScreen(screen)
    readonly property bool isTargetModalScreen: {
        for (const s of Screens.screens) {
            if (Hypr.monitorFor(s)?.focused)
                return root.screen === s;
        }
        return root.screen?.name === Quiet.primaryDisplayName;
    }
    readonly property bool showNearbyConfirm: Quiet.nearbyConfirmPending && isTargetModalScreen
    readonly property bool hasContent: screenState.osd
        || panels.osd.reveal > 0
        || panels.popouts.hasCurrent
        || panels.popoutsWrapper.offsetScale < 1
        || liveIsland.visible
        || showNearbyConfirm
        || nearbyConfirmBackdrop.opacity > 0.01
        || dockTip.visible

    name: "drawers"
    visible: hasContent
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    // Stay inside the panel's exclusive zone, whichever edge it is on.
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: showNearbyConfirm ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(dockTip.x)
        y: Math.round(dockTip.y)
        width: dockTip.opacity > 0.08 ? Math.round(dockTip.width) : 0
        height: dockTip.opacity > 0.08 ? Math.round(dockTip.height) : 0
        radius: Math.round(dockTip.radius)
    }

    mask: Region {
        Region { item: panels.osd.visible ? panels.osdWrapper : null }
        Region { item: panels.popouts.visible ? panels.popoutsWrapper : null }
        Region { item: liveIsland.shown ? liveIsland.pillItem : null }
        Region {
            // Fixed bounds avoid updating the compositor's input region on every animation frame.
            x: dockTip.goal.x
            y: dockTip.goal.y
            width: dockTip.previewing ? dockTip.goal.width : 0
            height: dockTip.previewing ? dockTip.goal.height : 0
        }
        Region { item: root.showNearbyConfirm ? nearbyConfirmBackdrop : null }
    }

    Connections {
        target: Quiet
        function onNearbyAttentionRequested(): void {
            if (root.isTargetModalScreen && root.menu)
                root.menu.page = "nearby";
        }
    }

    Panels {
        id: panels

        screen: root.screen
        screenState: root.screenState
        borderThickness: 8

        Surface { panel: panels.popoutsWrapper; visible: panels.popouts.visible }
    }

    readonly property int barAutoHideOffset: (Quiet.barAutoHide || root.topBar.hasFullscreen) ? root.topBar.outerExtent : 0

    LiveIsland {
        id: liveIsland

        suppressed: root.topBar.hasFullscreen
        primaryScreen: root.screen?.name === Quiet.primaryDisplayName
        anchors.horizontalCenter: parent.horizontalCenter
        y: Quiet.barVertical
            ? 16
            : (Quiet.barPosition === "bottom"
                ? parent.height - height - root.barAutoHideOffset - 22
                : root.barAutoHideOffset + 22)
        z: 5
    }

    DockTip {
        id: dockTip

        bar: root.topBar
        dockEdge: root.barAutoHideOffset
    }

    Rectangle {
        id: nearbyConfirmBackdrop

        visible: opacity > 0.01
        opacity: root.showNearbyConfirm ? 1 : 0
        anchors.fill: parent
        z: 20
        color: Quiet.light ? Qt.rgba(0.04, 0.07, 0.13, 0.24) : Qt.rgba(0, 0, 0, 0.50)

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(150)
                easing.type: Easing.OutCubic
            }
        }

        onVisibleChanged: {
            if (visible && root.showNearbyConfirm)
                nearbyConfirmCard.forceActiveFocus();
        }

        MouseArea {
            anchors.fill: parent
        }

        Item {
            id: nearbyConfirmCard

            width: Math.min(396, parent.width - 32)
            height: nearbyConfirmCol.implicitHeight + 48
            anchors.centerIn: parent
            scale: 0.96 + 0.04 * nearbyConfirmBackdrop.opacity
            focus: root.showNearbyConfirm
            Keys.onEscapePressed: Quiet.cancelNearbyStart()
            Keys.onReturnPressed: Quiet.confirmNearbyStart()
            Keys.onEnterPressed: Quiet.confirmNearbyStart()

            RectangularShadow {
                anchors.fill: nearbyConfirmFrame
                radius: nearbyConfirmFrame.radius
                blur: 36
                spread: -4
                offset.y: 12
                color: Quiet.light ? Qt.rgba(0.04, 0.09, 0.19, 0.22) : Qt.rgba(0, 0, 0, 0.60)
            }

            Rectangle {
                id: nearbyConfirmFrame

                anchors.fill: parent
                radius: 18
                color: Quiet.light ? "#fcfdff" : "#141925"
                border.width: 1
                border.color: Quiet.light ? Qt.rgba(0.06, 0.12, 0.26, 0.14) : Qt.rgba(1, 1, 1, 0.14)

                ColumnLayout {
                    id: nearbyConfirmCol

                    anchors.fill: parent
                    anchors.margins: 24
                    spacing: 0

                    Rectangle {
                        Layout.alignment: Qt.AlignHCenter
                        implicitWidth: 56
                        implicitHeight: 56
                        radius: 15
                        gradient: Gradient {
                            GradientStop { position: 0; color: "#4b8eff" }
                            GradientStop { position: 1; color: "#005cfe" }
                        }

                        Shape {
                            anchors.centerIn: parent
                            width: 16
                            height: 16
                            scale: 1.55
                            preferredRendererType: Shape.CurveRenderer
                            ShapePath {
                                strokeColor: "#ffffff"
                                strokeWidth: 1.5
                                capStyle: ShapePath.RoundCap
                                joinStyle: ShapePath.RoundJoin
                                fillColor: "transparent"
                                PathSvg {
                                    path: "M3.1 11.6 A6 6 0 1 1 12.9 11.6 M4.9 10.4 A3.8 3.8 0 1 1 11.1 10.4 M6.7 9.1 A1.6 1.6 0 1 1 9.3 9.1 M8 12.5 H8.1"
                                }
                            }
                        }
                    }

                    Text {
                        Layout.fillWidth: true
                        Layout.topMargin: 16
                        text: Quiet.nearbyConfirmReceive
                            ? Tr.tr("Pause Wi-Fi to receive files?")
                            : Tr.tr("Pause Wi-Fi to send files?")
                        color: Quiet.light ? "#151c28" : "#eef2f8"
                        font.pixelSize: Math.round(18 * GlobalConfig.appearance.font.scale)
                        font.weight: Font.DemiBold
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                    }

                    Text {
                        Layout.fillWidth: true
                        Layout.topMargin: 8
                        text: Tr.tr("Internet access will be temporarily unavailable during AirDrop transfer. Wi-Fi reconnects automatically when finished or stopped.")
                        color: Quiet.light ? "#5b667a" : "#97a3b8"
                        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                        lineHeight: 1.18
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 22
                        spacing: 10

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: 38
                            radius: 10
                            color: cancelMouse.pressed
                                ? (Quiet.light ? "#d8dfe9" : Qt.rgba(1, 1, 1, 0.14))
                                : (Quiet.light ? "#e6ebf2" : Qt.rgba(1, 1, 1, 0.08))

                            Text {
                                anchors.centerIn: parent
                                text: Tr.tr("Cancel")
                                color: Quiet.light ? "#151c28" : "#eef2f8"
                                font.pixelSize: Math.round(13.5 * GlobalConfig.appearance.font.scale)
                                font.weight: Font.Medium
                                textFormat: Text.PlainText
                            }

                            MouseArea {
                                id: cancelMouse
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: Quiet.cancelNearbyStart()
                            }
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: 38
                            radius: 10
                            color: confirmMouse.pressed ? "#004ad0" : "#005cfe"

                            Text {
                                anchors.centerIn: parent
                                text: Tr.tr("Continue")
                                color: "#ffffff"
                                font.pixelSize: Math.round(13.5 * GlobalConfig.appearance.font.scale)
                                font.weight: Font.Medium
                                textFormat: Text.PlainText
                            }

                            MouseArea {
                                id: confirmMouse
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: Quiet.confirmNearbyStart()
                            }
                        }
                    }
                }
            }
        }
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "rootWindow"
        component: root
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "interactionWrapper"
        component: panels
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "bar"
        component: root.topBar
    }

    ShellState.ComponentRef {
        screen: root.screen
        slot: "panels"
        component: panels
    }

    component Surface: Rectangle {
        required property Item panel

        x: panel.x
        y: panel.y
        width: panel.width
        height: panel.height
        z: -1
        visible: panel.visible
        color: Quiet.panel
        radius: 8
    }
}
