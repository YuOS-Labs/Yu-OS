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
        return root.screen === Screens.screens[0];
    }
    readonly property bool showNearbyConfirm: Quiet.nearbyConfirmPending && isTargetModalScreen
    readonly property bool keyboardMenu: screenState.session || screenState.sidebar || screenState.dashboard
    readonly property bool hasContent: screenState.osd
        || screenState.session
        || screenState.dashboard
        || screenState.utilities
        || screenState.sidebar
        || panels.osd.reveal > 0
        || panels.notifications.implicitHeight > 0
        || Notifs.popups.length > 0
        || panels.popouts.hasCurrent
        || panels.popoutsWrapper.offsetScale < 1
        || liveIsland.visible
        || showNearbyConfirm
        || nearbyConfirmBackdrop.opacity > 0.01
        || root.topBar.dockTooltip !== ""
        || (root.menu !== null && root.menu.trayHoverText !== "")
        || (root.topBar.previewDesktopId !== "" && dockPreview.windows.length > 0 && root.topBar.menuPage === "")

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
    WlrLayershell.keyboardFocus: (keyboardMenu || showNearbyConfirm) ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    mask: Region {
        Region { item: panels.notifications.visible ? panels.notifications : null }
        Region { item: panels.dashboard.visible ? panels.dashboard : null }
        Region { item: panels.session.visible ? panels.sessionWrapper : null }
        Region { item: panels.sidebar.visible ? panels.sidebar : null }
        Region { item: panels.osd.visible ? panels.osdWrapper : null }
        Region { item: panels.utilities.visible ? panels.utilities : null }
        Region { item: panels.popouts.visible ? panels.popoutsWrapper : null }
        Region { item: liveIsland.shown ? liveIsland.pillItem : null }
        Region { item: dockPreview.visible ? dockPreview : null }
        Region { item: root.showNearbyConfirm ? nearbyConfirmBackdrop : null }
    }

    Connections {
        target: Quiet
        function onNearbyAttentionRequested(): void {
            if (root.isTargetModalScreen && root.menu)
                root.menu.page = "nearby";
        }
    }

    HyprlandFocusGrab {
        active: root.keyboardMenu
        windows: [root, root.topBar]
        onCleared: {
            root.screenState.session = false;
            root.screenState.sidebar = false;
            root.screenState.dashboard = false;
        }
    }

    Panels {
        id: panels

        screen: root.screen
        screenState: root.screenState
        borderThickness: 8

        Surface { panel: panels.dashboard }
        Surface { panel: panels.sessionWrapper; visible: panels.session.visible }
        Surface { panel: panels.sidebar }
        Surface { panel: panels.utilities }
        Surface { panel: panels.popoutsWrapper; visible: panels.popouts.visible }
    }

    readonly property int barAutoHideOffset: (Quiet.barAutoHide || root.topBar.hasFullscreen) ? root.topBar.outerExtent : 0

    LiveIsland {
        id: liveIsland

        suppressed: root.topBar.hasFullscreen
        primaryScreen: root.screen === Screens.screens[0]
        anchors.horizontalCenter: parent.horizontalCenter
        y: Quiet.barVertical
            ? 16
            : (Quiet.barPosition === "bottom"
                ? parent.height - height - root.barAutoHideOffset - 22
                : root.barAutoHideOffset + 22)
        z: 5
    }

    Rectangle {
        id: dockLabel

        // Keep the label out of the input mask so it cannot intercept clicks.
        visible: !root.topBar.usesMagLabel && root.topBar.dockTooltip !== ""
        x: Quiet.barPosition === "left" ? root.barAutoHideOffset + 6
            : Quiet.barPosition === "right" ? parent.width - width - root.barAutoHideOffset - 6
            : Math.max(6, Math.min(parent.width - width - 6, Math.round(root.topBar.dockTooltipPos - width / 2)))
        y: Quiet.barVertical
            ? Math.max(6, Math.min(parent.height - height - 6, Math.round(root.topBar.dockTooltipPos - height / 2)))
            : Quiet.barPosition === "bottom" ? parent.height - height - root.barAutoHideOffset - 6 : root.barAutoHideOffset + 6
        width: Math.min(label.implicitWidth + 16, 176, Math.max(0, parent.width - 12))
        height: label.implicitHeight + 8
        radius: 5
        color: Quiet.panel
        border.color: Quiet.line

        Text {
            id: label

            anchors.fill: parent
            anchors.leftMargin: 8
            anchors.rightMargin: 8
            text: root.topBar.dockTooltip
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            maximumLineCount: 1
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
    }

    Rectangle {
        id: trayLabel

        // Click-through tooltip positioned to the right of the tray popup so it never covers icons.
        readonly property string tipText: root.menu ? (root.menu.trayHoverText || "") : ""
        readonly property real popupLeft: root.menu
            ? (root.menu.anchors.left ? root.menu.margins.left : (parent.width - root.menu.margins.right - root.menu.width))
            : 0
        readonly property real popupRight: root.menu ? (popupLeft + root.menu.width) : 0
        readonly property real popupTop: root.menu
            ? (root.menu.anchors.bottom ? (parent.height - root.menu.margins.bottom - root.menu.height) : root.menu.margins.top)
            : 0
        readonly property real preferredRightX: popupRight + 8

        visible: tipText !== ""
        z: 10
        width: Math.min(trayLabelText.implicitWidth + 16, 220, Math.max(0, parent.width - 12))
        height: trayLabelText.implicitHeight + 8
        x: preferredRightX + width <= parent.width - 6
            ? preferredRightX
            : Math.max(6, popupLeft - width - 8)
        y: Math.max(6, Math.min(parent.height - height - 6, Math.round(popupTop + (root.menu ? root.menu.trayHoverLocalY : 0) - height / 2)))
        radius: 6
        color: Quiet.panel
        border.width: 1
        border.color: Quiet.line

        Text {
            id: trayLabelText

            anchors.fill: parent
            anchors.leftMargin: 8
            anchors.rightMargin: 8
            text: trayLabel.tipText
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            maximumLineCount: 1
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
    }

    QuietSurface {
        id: dockPreview

        readonly property var windows: (root.topBar.previewWindows ?? []).slice(0, 4)
        visible: root.topBar.previewDesktopId !== "" && windows.length > 0 && root.topBar.menuPage === ""
        radius: 12
        border.width: 1
        border.color: Quiet.floatingLine
        width: (Quiet.barVertical ? previewCol.implicitWidth : previewRow.implicitWidth) + 16
        height: (Quiet.barVertical ? previewCol.implicitHeight : previewRow.implicitHeight) + 16

        x: Quiet.barPosition === "left" ? root.barAutoHideOffset + 6
            : Quiet.barPosition === "right" ? Math.max(6, parent.width - width - root.barAutoHideOffset - 6)
            : Math.max(8, Math.min(parent.width - width - 8, Math.round(root.topBar.previewAnchorPos - width / 2)))
        y: Quiet.barVertical
            ? Math.max(8, Math.min(parent.height - height - 8, Math.round(root.topBar.previewAnchorPos - height / 2)))
            : Quiet.barPosition === "bottom" ? Math.max(6, parent.height - height - root.barAutoHideOffset - 6) : root.barAutoHideOffset + 6

        HoverHandler {
            id: previewHover
            onHoveredChanged: root.topBar.previewPopupHovered = hovered
        }

        Row {
            id: previewRow
            visible: !Quiet.barVertical
            anchors.centerIn: parent
            spacing: 8

            Repeater {
                model: !Quiet.barVertical && dockPreview.visible ? dockPreview.windows : []
                delegate: WindowPreviewCard {}
            }
        }

        Column {
            id: previewCol
            visible: Quiet.barVertical
            anchors.centerIn: parent
            spacing: 8

            Repeater {
                model: Quiet.barVertical && dockPreview.visible ? dockPreview.windows : []
                delegate: WindowPreviewCard {}
            }
        }
    }

    component WindowPreviewCard: Rectangle {
        id: card

        required property var modelData
        width: 212
        height: 154
        radius: 9
        color: cardMouse.containsMouse ? Quiet.selected : Quiet.field
        border.width: modelData.activated ? 1.5 : 1
        border.color: modelData.activated ? Quiet.accent : Quiet.line

        Column {
            anchors.fill: parent
            anchors.margins: 8
            spacing: 6

            Item {
                width: parent.width
                height: 22

                Image {
                    id: cardIcon
                    anchors.left: parent.left
                    anchors.verticalCenter: parent.verticalCenter
                    width: 16
                    height: 16
                    sourceSize: Qt.size(16, 16)
                    source: Quiet.icon(root.topBar.previewDesktopId)
                    fillMode: Image.PreserveAspectFit
                    asynchronous: true
                }

                Text {
                    anchors.left: cardIcon.right
                    anchors.leftMargin: 6
                    anchors.right: closeBtn.left
                    anchors.rightMargin: 4
                    anchors.verticalCenter: parent.verticalCenter
                    text: card.modelData.title || Quiet.title(root.topBar.previewDesktopId)
                    color: Quiet.ink
                    font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    textFormat: Text.PlainText
                }

                QuietButton {
                    id: closeBtn
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: 20
                    height: 20
                    padding: 0
                    z: 2
                    text: "\u00d7"
                    onClicked: {
                        if (card.modelData)
                            card.modelData.close();
                    }
                }
            }

            Rectangle {
                width: parent.width
                height: 110
                radius: 6
                color: Quiet.panelTop
                clip: true

                ScreencopyView {
                    id: liveView
                    anchors.centerIn: parent
                    captureSource: dockPreview.visible ? card.modelData : null
                    live: dockPreview.visible
                    paintCursor: false
                    constraintSize: Qt.size(196, 110)
                    visible: hasContent
                }

                Image {
                    anchors.centerIn: parent
                    width: 40
                    height: 40
                    sourceSize: Qt.size(40, 40)
                    source: Quiet.icon(root.topBar.previewDesktopId)
                    fillMode: Image.PreserveAspectFit
                    visible: !liveView.hasContent
                    opacity: 0.85
                }
            }
        }

        MouseArea {
            id: cardMouse
            anchors.fill: parent
            anchors.topMargin: 28
            hoverEnabled: true
            acceptedButtons: Qt.LeftButton
            onClicked: {
                const tl = card.modelData;
                const desktopId = root.topBar.previewDesktopId;
                root.topBar.closePreview();
                root.topBar.launched();
                if (desktopId && root.topBar.genieOverlay
                    && root.topBar.genieOverlay.restoreDesktopApp(desktopId, root.topBar.iconRectFor(desktopId)))
                    return;
                if (tl)
                    Quiet.activateToplevel(tl, desktopId || "");
            }
        }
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
                duration: 150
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
