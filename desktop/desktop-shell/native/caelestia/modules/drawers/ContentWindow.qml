pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Shapes
import Caelestia.Config
import Caelestia.I18n
import Quickshell
import Quickshell.Wayland
import qs.components
import qs.components.containers
import qs.services

// What appears beside the Dock and goes again by itself.
StyledWindow {
    id: root

    required property StyledWindow topBar
    property var menu: null
    readonly property bool isTargetModalScreen: {
        for (const s of Screens.screens) {
            if (Hypr.monitorFor(s)?.focused)
                return root.screen === s;
        }
        return root.screen?.name === Quiet.primaryDisplayName;
    }
    readonly property bool showNearbyConfirm: Quiet.nearbyConfirmPending && isTargetModalScreen
    // A Dock that hides itself reserves no room, so this window lies under it.
    readonly property real dockEdge: Quiet.barAutoHide || topBar.hasFullscreen ? topBar.outerExtent * topBar.slideProgress : 0

    name: "drawers"
    visible: tip.visible || island.active || showNearbyConfirm || nearbyConfirmBackdrop.opacity > 0.01
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    // Stay inside the panel's exclusive zone, whichever edge it is on.
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0
    // A film in fullscreen covers everything below this layer, and its volume changes too.
    WlrLayershell.layer: topBar.hasFullscreen ? WlrLayer.Overlay : WlrLayer.Top
    WlrLayershell.keyboardFocus: showNearbyConfirm ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(tip.x)
        y: Math.round(tip.y)
        width: tip.opacity > 0.08 ? Math.round(tip.width) : 0
        height: tip.opacity > 0.08 ? Math.round(tip.height) : 0
        radius: Math.round(tip.radius)

        Region {
            x: Math.round(island.glass.x)
            y: Math.round(island.glass.parent.y + island.glass.y)
            width: island.active ? Math.round(island.glass.width) : 0
            height: island.active ? Math.round(island.glass.height) : 0
            radius: Math.round(island.glass.radius)
        }
    }

    // Fixed bounds avoid updating the compositor's input region on every animation frame.
    mask: Region {
        x: tip.goal.x
        y: tip.goal.y
        width: tip.previewing ? tip.goal.width : 0
        height: tip.previewing ? tip.goal.height : 0

        Region {
            x: island.rest.x
            y: island.rest.y
            width: island.shown ? island.rest.width : 0
            height: island.shown ? island.rest.height : 0
        }

        Region {
            item: root.showNearbyConfirm ? nearbyConfirmBackdrop : null
        }
    }

    Connections {
        target: Quiet
        function onNearbyAttentionRequested(): void {
            if (root.isTargetModalScreen && root.menu)
                root.menu.page = "nearby";
        }
    }

    DockTip {
        id: tip

        bar: root.topBar
        dockEdge: root.dockEdge
    }

    LiveIsland {
        id: island

        anchors.fill: parent
        bar: root.topBar
        dockEdge: root.dockEdge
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
        slot: "bar"
        component: root.topBar
    }
}
