pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Shapes
import Quickshell
import Quickshell.Bluetooth
import Quickshell.Wayland
import Quickshell.Services.UPower
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

StyledWindow {
    id: root

    signal menuRequested(string name)
    signal pinMenuRequested(string desktopId, real position)
    signal barMenuRequested(real position)
    signal launched()

    property string menuPage
    property DockItem hoveredApp
    property string previewDesktopId: ""
    property real previewAnchorPos: 0
    property bool previewPopupHovered: false
    property bool autoHideRevealed: false

    readonly property bool isVertical: Quiet.barVertical
    readonly property int barThickness: Quiet.barHeight
    readonly property int padCross: barThickness <= 38 ? 3 : (barThickness <= 48 ? 5 : 6)
    readonly property int btnSize: Math.max(28, barThickness - padCross * 2)
    readonly property int itemWidth: isVertical ? btnSize : Math.max(32, btnSize + 4)
    readonly property int itemHeight: isVertical ? Math.max(32, btnSize + 4) : btnSize
    readonly property int itemSpacing: barThickness >= 52 ? 4 : 3
    readonly property int itemStep: (isVertical ? itemHeight : itemWidth) + itemSpacing
    readonly property int iconPx: Math.min(Quiet.barIconPx, Math.max(16, btnSize - 6))
    readonly property real logoScale: Math.min(26, Math.max(18, iconPx)) / 24.0
    readonly property bool barShown: !Quiet.barAutoHide
        || autoHideRevealed
        || barHover.hovered
        || root.menuPage !== ""
        || root.previewDesktopId !== ""
        || root.previewPopupHovered
        || Quiet.reordering
        || Quiet.agentVoiceActive
    property real slideProgress: barShown ? 1 : 0
    readonly property int agentAnchorX: isVertical
        ? (Quiet.barPosition === "right" ? Math.max(0, (screen ? Math.round(screen.width) : 1280) - barThickness) : 0)
        : Math.round(leading.x)
    readonly property int agentAnchorY: isVertical
        ? Math.round(verticalLeading.y)
        : (Quiet.barPosition === "bottom" ? Math.max(0, (screen ? Math.round(screen.height) : 800) - barThickness) : 0)

    function publishAgentAnchor(): void {
        const primary = !Hypr.focusedMonitor
            || (screen && screen.name === Hypr.focusedMonitor.name)
            || screen === Screens.screens[0];
        if (!primary)
            return;
        Quiet.updateAgentAnchor({
            visible: root.visible && Quiet.barShowAgent,
            position: Quiet.barPosition,
            alignment: Quiet.barAlignment,
            x: root.agentAnchorX,
            y: root.agentAnchorY,
            size: root.btnSize,
            barThickness: root.barThickness,
            autoHide: Quiet.barAutoHide,
            screenWidth: screen ? Math.round(screen.width) : 0,
            screenHeight: screen ? Math.round(screen.height) : 0
        });
    }

    Component.onCompleted: Qt.callLater(publishAgentAnchor)
    onVisibleChanged: Qt.callLater(publishAgentAnchor)
    onWidthChanged: Qt.callLater(publishAgentAnchor)
    onHeightChanged: Qt.callLater(publishAgentAnchor)
    onAgentAnchorXChanged: Qt.callLater(publishAgentAnchor)
    onAgentAnchorYChanged: Qt.callLater(publishAgentAnchor)
    onBarThicknessChanged: Qt.callLater(publishAgentAnchor)
    onBtnSizeChanged: Qt.callLater(publishAgentAnchor)
    readonly property var previewWindows: Quiet.windowsFor(previewDesktopId)
    readonly property string dockTooltip: {
        if (!hoveredApp || hoverDelay.running || hoveredApp.view.moving || previewDesktopId !== "")
            return "";
        if (Quiet.windowsFor(hoveredApp.desktopId).length > 0)
            return "";
        const { name, description } = hoveredApp.Accessible;
        return description ? `${name} \u00b7 ${description}` : name;
    }
    // Center of the hovered icon along the panel axis, in screen coordinates.
    readonly property real dockTooltipPos: !hoveredApp ? 0 : isVertical
        ? verticalLeading.y + vDock.y + hoveredApp.y - vDock.contentY + hoveredApp.height / 2
        : leading.x + dock.x + hoveredApp.x - dock.contentX + hoveredApp.width / 2

    Behavior on slideProgress {
        NumberAnimation {
            duration: 180
            easing.type: Easing.OutCubic
        }
    }

    onMenuPageChanged: {
        if (menuPage === "" && Quiet.barAutoHide && !barHover.hovered)
            autoHideTimer.restart();
    }

    onBarShownChanged: {
        if (barShown)
            autoHideTimer.stop();
    }

    Timer {
        id: autoHideTimer
        interval: 450
        onTriggered: root.autoHideRevealed = false
    }

    Connections {
        target: Quiet
        function onBarAutoHideChanged(): void {
            if (!Quiet.barAutoHide) {
                autoHideTimer.stop();
                root.autoHideRevealed = false;
            }
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarPositionChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarAlignmentChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarShowAgentChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
    }

    Connections {
        target: Hypr
        function onFocusedMonitorChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
    }

    function closePreview(): void {
        previewOpenTimer.stop();
        previewCloseTimer.stop();
        previewDesktopId = "";
        previewPopupHovered = false;
    }

    onHoveredAppChanged: {
        if (hoveredApp) {
            previewCloseTimer.stop();
            hoverDelay.restart();
            const wins = Quiet.windowsFor(hoveredApp.desktopId);
            if (wins.length > 0) {
                if (previewDesktopId !== "") {
                    previewDesktopId = hoveredApp.desktopId;
                    previewAnchorPos = dockTooltipPos;
                } else {
                    previewOpenTimer.restart();
                }
            } else {
                previewOpenTimer.stop();
                if (!previewPopupHovered)
                    previewCloseTimer.restart();
            }
        } else {
            hoverDelay.stop();
            previewOpenTimer.stop();
            if (!previewPopupHovered)
                previewCloseTimer.restart();
        }
    }

    onPreviewPopupHoveredChanged: {
        if (previewPopupHovered)
            previewCloseTimer.stop();
        else if (!hoveredApp)
            previewCloseTimer.restart();
    }

    Timer {
        id: hoverDelay
        interval: 450
    }

    Timer {
        id: previewOpenTimer
        interval: 220
        onTriggered: {
            if (root.hoveredApp && Quiet.windowsFor(root.hoveredApp.desktopId).length > 0) {
                root.previewDesktopId = root.hoveredApp.desktopId;
                root.previewAnchorPos = root.dockTooltipPos;
            }
        }
    }

    Timer {
        id: previewCloseTimer
        interval: 240
        onTriggered: {
            if (!root.previewPopupHovered && (!root.hoveredApp || Quiet.windowsFor(root.hoveredApp.desktopId).length === 0))
                root.previewDesktopId = "";
        }
    }

    name: "yuos-top-bar"
    anchors {
        top: Quiet.barPosition !== "bottom"
        bottom: Quiet.barPosition !== "top"
        left: Quiet.barPosition !== "right"
        right: Quiet.barPosition !== "left"
    }
    implicitWidth: isVertical ? barThickness : (screen ? screen.width : 1280)
    implicitHeight: isVertical ? (screen ? screen.height : 800) : barThickness
    exclusiveZone: !visible || Quiet.barAutoHide ? 0 : barThickness
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    mask: Region {
        readonly property bool collapsed: Quiet.barAutoHide && !root.barShown
        x: collapsed && Quiet.barPosition === "right" ? Math.max(0, root.width - 4) : 0
        y: collapsed && Quiet.barPosition === "bottom" ? Math.max(0, root.height - 4) : 0
        width: collapsed && root.isVertical ? 4 : root.width
        height: collapsed && !root.isVertical ? 4 : root.height
    }

    Item {
        id: hoverRoot
        anchors.fill: parent

        HoverHandler {
            id: barHover
            onHoveredChanged: {
                if (hovered) {
                    autoHideTimer.stop();
                    root.autoHideRevealed = true;
                } else if (Quiet.barAutoHide) {
                    autoHideTimer.restart();
                }
            }
        }

        Item {
            id: barContainer
            width: parent.width
            height: parent.height
        x: !root.isVertical ? 0 : (Quiet.barPosition === "left"
            ? -(1 - root.slideProgress) * root.barThickness
            : (1 - root.slideProgress) * root.barThickness)
        y: root.isVertical ? 0 : (Quiet.barPosition === "top"
            ? -(1 - root.slideProgress) * root.barThickness
            : (1 - root.slideProgress) * root.barThickness)

        Rectangle {
            id: barSurface
            anchors.fill: parent
            radius: 0
            border.width: 0
            gradient: Gradient {
                GradientStop { position: 0; color: Quiet.barPanelTop }
                GradientStop { position: 1; color: Quiet.barPanel }
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                onClicked: mouse => root.barMenuRequested(root.isVertical ? mouse.y : mouse.x)
            }

            // Clean 1px inner edge hairline facing the workspace (Windows taskbar style).
            Rectangle {
                z: 5
                color: Quiet.barLine
                x: Quiet.barPosition === "left" ? parent.width - 1 : 0
                y: Quiet.barPosition === "top" ? parent.height - 1 : 0
                width: root.isVertical ? 1 : parent.width
                height: root.isVertical ? parent.height : 1
            }
        }

    Column {
        id: verticalLeading
        visible: root.isVertical
        readonly property int prefixHeight: Quiet.barShowAgent ? (root.btnSize + 1 + spacing * 2) : 0
        y: {
            if (Quiet.barAlignment === "center") {
                const centered = Math.round((barSurface.height - height) / 2);
                const maxY = Math.max(8, verticalStatus.y - height - 8);
                return Math.max(8, Math.min(centered, maxY));
            }
            return 8;
        }
        anchors.horizontalCenter: barSurface.horizontalCenter
        spacing: root.itemSpacing + 2

        QuietButton {
            visible: Quiet.barShowAgent
            barTone: true
            width: root.btnSize
            height: root.btnSize
            anchors.horizontalCenter: parent.horizontalCenter
            Accessible.name: Tr.tr("Yu Agent")
            onClicked: {
                root.launched();
                Quiet.activate(DesktopMenu.agent);
            }

            contentItem: AgentLogo {}
        }

        Rectangle {
            visible: Quiet.barShowAgent
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.max(16, Math.round(root.btnSize * 0.58))
            height: 1
            color: Quiet.barLine
        }

        ListView {
            id: vDock
            width: root.itemWidth
            height: Math.min(Math.max(0, count * root.itemStep - root.itemSpacing),
                Math.max(0, verticalStatus.y - 16 - verticalLeading.prefixHeight))
            anchors.horizontalCenter: parent.horizontalCenter
            orientation: ListView.Vertical
            boundsBehavior: Flickable.StopAtBounds
            spacing: root.itemSpacing
            clip: true
            reuseItems: true
            model: Quiet.dock

            moveDisplaced: Transition {
                NumberAnimation {
                    properties: "y"
                    duration: 130
                    easing.type: Easing.OutCubic
                }
            }

            delegate: DockItem {
                view: vDock
                bar: root
            }
        }
    }

    Column {
        id: verticalStatus
        visible: root.isVertical
        anchors.bottom: barSurface.bottom
        anchors.bottomMargin: 8
        anchors.horizontalCenter: barSurface.horizontalCenter
        spacing: 4

        QuietButton {
            visible: Ime.available
            barTone: true
            width: root.btnSize
            height: Math.max(24, root.btnSize - 4)
            padding: 0
            anchors.horizontalCenter: parent.horizontalCenter
            Accessible.name: Tr.tr("Input method")
            onClicked: Ime.toggle()

            contentItem: Text {
                text: Ime.label
                color: Quiet.barInk
                font.pixelSize: 11
                font.weight: Font.DemiBold
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                textFormat: Text.PlainText
            }
        }

        QuietButton {
            barTone: true
            width: root.btnSize
            height: root.btnSize
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "notifications"
            Accessible.name: Tr.tr("Notifications")
            onClicked: root.menuRequested("notifications")

            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: "M8 2.2 C5.6 2.2 4 4 4 6.5 V10 L2.6 11.6 H13.4 L12 10 V6.5 C12 4 10.4 2.2 8 2.2 Z M6.6 13.2 A1.5 1.5 0 0 0 9.4 13.2"
                }
                Rectangle {
                    visible: Quiet.barShowBadges && Notifs.notClosed.length > 0
                    anchors.right: parent.right
                    anchors.top: parent.top
                    width: Math.max(14, vBadgeCount.implicitWidth + 6)
                    height: 14
                    radius: 7
                    color: Quiet.barAccent
                    Text {
                        id: vBadgeCount
                        anchors.centerIn: parent
                        text: String(Notifs.notClosed.length)
                        color: "#ffffff"
                        font.pixelSize: 9
                        font.weight: Font.Bold
                    }
                }
            }
        }

        QuietButton {
            barTone: true
            width: root.btnSize
            height: root.btnSize
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "control"
            Accessible.name: Tr.tr("Control Center")
            onClicked: root.menuRequested("control")
            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: Nmcli.activeEthernet
                        ? "M3.5 3.5 H12.5 V9.5 H3.5 Z M8 9.5 V13 M4.5 13 H11.5"
                        : "M1.8 5.4 Q8 0.2 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                    opacity: Nmcli.activeEthernet || Nmcli.active ? 1 : 0.45
                }
            }
        }

        QuietButton {
            barTone: true
            width: Math.max(root.btnSize, 32)
            height: root.btnSize
            padding: 0
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "overview"
            Accessible.name: Tr.tr("Desktop overview")
            onClicked: root.menuRequested("overview")

            contentItem: Item {
                Column {
                    anchors.centerIn: parent
                    spacing: 1

                    Text {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: Time.format(Quiet.barShowSeconds ? "hh:mm:ss" : "hh:mm")
                        color: Quiet.barInk
                        font.pixelSize: Quiet.barShowSeconds ? 9 : 10
                        font.weight: Font.Medium
                        lineHeight: 1.0
                        textFormat: Text.PlainText
                    }
                    Text {
                        visible: Quiet.barShowDate
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: Time.format("M/d")
                        color: Quiet.barInk
                        font.pixelSize: 10
                        font.weight: Font.Medium
                        lineHeight: 1.0
                        textFormat: Text.PlainText
                    }
                }
            }
        }

        QuietButton {
            barTone: true
            width: root.btnSize
            height: root.btnSize
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "power" || root.menuPage === "logout"
            Accessible.name: Tr.tr("Power menu")
            onClicked: root.menuRequested("power")
            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: "M8 1.5 V7 M4.3 4.2 A5.4 5.4 0 1 0 11.7 4.2"
                }
            }
        }
    }

    Row {
        id: leading
        visible: !root.isVertical
        readonly property int prefixWidth: Quiet.barShowAgent ? (root.btnSize + 1 + spacing * 2) : 0

        x: {
            if (Quiet.barAlignment === "center") {
                const centered = Math.round((barSurface.width - width) / 2);
                const maxX = Math.max(8, status.x - width - 8);
                return Math.max(8, Math.min(centered, maxX));
            }
            return 8;
        }
        anchors.verticalCenter: barSurface.verticalCenter
        height: root.btnSize
        spacing: root.itemSpacing + 2

        QuietButton {
            visible: Quiet.barShowAgent
            barTone: true
            width: root.btnSize
            height: root.btnSize
            anchors.verticalCenter: parent.verticalCenter
            objectName: "taskbarLogo"
            Accessible.name: Tr.tr("Yu Agent")
            onClicked: {
                root.launched();
                Quiet.activate(DesktopMenu.agent);
            }

            contentItem: AgentLogo {}
        }

        Rectangle {
            visible: Quiet.barShowAgent
            anchors.verticalCenter: parent.verticalCenter
            width: 1
            height: Math.max(16, Math.round(root.btnSize * 0.58))
            color: Quiet.barLine
        }

        ListView {
            id: dock

            width: Math.min(Math.max(0, count * root.itemStep - root.itemSpacing),
                Math.max(0, status.x - 16 - leading.prefixWidth))
            height: root.itemHeight
            anchors.verticalCenter: parent.verticalCenter
            orientation: ListView.Horizontal
            boundsBehavior: Flickable.StopAtBounds
            spacing: root.itemSpacing
            clip: true
            reuseItems: true
            model: Quiet.dock

            moveDisplaced: Transition {
                NumberAnimation {
                    properties: "x"
                    duration: 130
                    easing.type: Easing.OutCubic
                }
            }

            WheelHandler {
                orientation: Qt.Vertical
                onWheel: event => dock.contentX = Math.max(0,
                    Math.min(dock.contentWidth - dock.width, dock.contentX - event.angleDelta.y))
            }

            delegate: DockItem {
                view: dock
                bar: root
            }
        }

    }

    Row {
        id: status
        visible: !root.isVertical

        anchors.right: barSurface.right
        anchors.rightMargin: 8
        anchors.verticalCenter: barSurface.verticalCenter
        height: root.btnSize
        spacing: 4

        QuietButton {
            visible: Quiet.barShowMedia && Players.active !== null
            barTone: true
            height: root.btnSize
            leftPadding: 10
            rightPadding: 12
            highlighted: root.menuPage === "overview"
            Accessible.name: Tr.tr("Now playing")
            onClicked: root.menuRequested("overview")

            contentItem: Row {
                spacing: 7
                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Repeater {
                        model: [0.55, 1.0, 0.7]
                        delegate: Rectangle {
                            required property real modelData
                            anchors.verticalCenter: parent.verticalCenter
                            width: 2.4
                            height: Players.active?.isPlaying ? Math.round(12 * modelData) : 4
                            radius: 1.2
                            color: Quiet.barAccent
                            Behavior on height { Anim { type: Anim.FastEffects } }
                        }
                    }
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(140, implicitWidth)
                    text: Players.active?.trackTitle || Players.active?.identity || ""
                    color: Quiet.barInk
                    font.pixelSize: 12
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }
            }
        }

        QuietButton {
            visible: Ime.available
            barTone: true
            width: Math.max(28, root.btnSize - 2)
            height: root.btnSize
            padding: 0
            Accessible.name: Tr.tr("Input method")
            onClicked: Ime.toggle()

            contentItem: Text {
                text: Ime.label
                color: Quiet.barInk
                font.pixelSize: 11
                font.weight: Font.DemiBold
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                textFormat: Text.PlainText
            }
        }

        QuietButton {
            barTone: true
            width: (Quiet.barShowBadges && Notifs.notClosed.length > 0) ? Math.max(46, root.btnSize + 14) : root.btnSize
            height: root.btnSize
            highlighted: root.menuPage === "notifications"
            Accessible.name: Tr.tr("Notifications")
            onClicked: root.menuRequested("notifications")

            contentItem: Item {
                Row {
                    anchors.centerIn: parent
                    spacing: 4
                    StatusIcon {
                        anchors.verticalCenter: parent.verticalCenter
                        drawing: "M8 2.2 C5.6 2.2 4 4 4 6.5 V10 L2.6 11.6 H13.4 L12 10 V6.5 C12 4 10.4 2.2 8 2.2 Z M6.6 13.2 A1.5 1.5 0 0 0 9.4 13.2"
                    }
                    Rectangle {
                        visible: Quiet.barShowBadges && Notifs.notClosed.length > 0
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.max(16, badgeCount.implicitWidth + 8)
                        height: 16
                        radius: 8
                        color: Quiet.barAccent
                        Text {
                            id: badgeCount
                            anchors.centerIn: parent
                            text: String(Notifs.notClosed.length)
                            color: "#ffffff"
                            font.pixelSize: 10
                            font.weight: Font.Bold
                        }
                    }
                }
            }
        }

        QuietButton {
            barTone: true
            width: UPower.displayDevice.isLaptopBattery
                ? (Quiet.barShowBatteryPercent ? 124 : 96)
                : 74
            height: root.btnSize
            highlighted: root.menuPage === "control"
            Accessible.name: Tr.tr("Control Center")
            onClicked: root.menuRequested("control")

            contentItem: Item {
                Row {
                    anchors.centerIn: parent
                    spacing: 6
                    StatusIcon {
                        anchors.verticalCenter: parent.verticalCenter
                        drawing: Nmcli.activeEthernet
                            ? "M3.5 3.5 H12.5 V9.5 H3.5 Z M8 9.5 V13 M4.5 13 H11.5"
                            : "M1.8 5.4 Q8 0.2 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                        opacity: Nmcli.activeEthernet || Nmcli.active ? 1 : 0.45
                    }
                    StatusIcon {
                        anchors.verticalCenter: parent.verticalCenter
                        drawing: "M8 1.8 L11.8 5.2 4.2 11.4 M8 14.2 L11.8 10.8 4.2 4.6 M8 1.8 V14.2"
                        opacity: Bluetooth.defaultAdapter?.enabled ? 1 : 0.45
                    }
                    StatusIcon {
                        anchors.verticalCenter: parent.verticalCenter
                        drawing: Audio.muted
                            ? "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.8 L14.4 10.2 M14.4 5.8 L11.2 10.2"
                            : "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.4 Q13 8 11.2 10.6"
                        opacity: Audio.muted ? 0.45 : 1
                    }
                    Item {
                        id: batteryIcon

                        readonly property bool charging: [
                            UPowerDeviceState.Charging,
                            UPowerDeviceState.PendingCharge,
                            UPowerDeviceState.FullyCharged
                        ].includes(UPower.displayDevice.state)

                        anchors.verticalCenter: parent.verticalCenter
                        visible: UPower.displayDevice.isLaptopBattery
                        width: 18
                        height: 13

                        Rectangle {
                            id: batteryBody
                            anchors.left: parent.left
                            anchors.verticalCenter: parent.verticalCenter
                            width: 15
                            height: 10
                            radius: 2.5
                            color: "transparent"
                            border.width: 1.2
                            border.color: Quiet.barInk

                            Rectangle {
                                x: 2
                                y: 2
                                width: Math.max(2, Math.round(UPower.displayDevice.percentage * 11))
                                height: 6
                                radius: 1.2
                                color: batteryIcon.charging
                                    ? "#32d74b"
                                    : (UPower.displayDevice.percentage < 0.2 ? "#ff453a" : Quiet.barInk)
                            }
                        }
                        Rectangle {
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            width: 1.8
                            height: 4
                            radius: 0.9
                            color: Quiet.barInk
                        }
                        Shape {
                            visible: batteryIcon.charging
                            anchors.centerIn: batteryBody
                            width: 9
                            height: 13
                            preferredRendererType: Shape.CurveRenderer

                            ShapePath {
                                strokeColor: Qt.rgba(Quiet.barPanel.r, Quiet.barPanel.g, Quiet.barPanel.b, 1)
                                strokeWidth: 1.8
                                capStyle: ShapePath.RoundCap
                                joinStyle: ShapePath.RoundJoin
                                fillColor: "transparent"
                                PathSvg { path: "M5.6 0.5 L1.4 7.2 H4.4 L3.4 12.5 L7.6 5.8 H4.6 Z" }
                            }
                            ShapePath {
                                strokeColor: "transparent"
                                strokeWidth: 0
                                fillColor: Quiet.barInk
                                PathSvg { path: "M5.6 0.5 L1.4 7.2 H4.4 L3.4 12.5 L7.6 5.8 H4.6 Z" }
                            }
                        }
                    }
                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: UPower.displayDevice.isLaptopBattery && Quiet.barShowBatteryPercent
                            ? `${Math.round(UPower.displayDevice.percentage * 100)}%` : ""
                        visible: text.length > 0
                        color: Quiet.barInk
                        font.pixelSize: 11
                        font.weight: Font.Medium
                    }
                }
            }
        }

        QuietButton {
            barTone: true
            height: root.btnSize
            topPadding: 0
            bottomPadding: 0
            leftPadding: 8
            rightPadding: 8
            highlighted: root.menuPage === "overview"
            Accessible.name: Tr.tr("Desktop overview")
            onClicked: root.menuRequested("overview")

            contentItem: Item {
                implicitWidth: Quiet.barShowDate
                    ? Math.max(clockTime.implicitWidth, clockDate.implicitWidth)
                    : clockTime.implicitWidth
                implicitHeight: clockCol.implicitHeight

                Column {
                    id: clockCol
                    anchors.centerIn: parent
                    width: parent.implicitWidth
                    spacing: root.barThickness <= 38 ? 0 : 1

                    Text {
                        id: clockTime
                        width: parent.width
                        horizontalAlignment: Quiet.barShowDate ? Text.AlignRight : Text.AlignHCenter
                        text: Time.format(Quiet.barShowSeconds ? "hh:mm:ss" : "hh:mm")
                        color: Quiet.barInk
                        font.pixelSize: Quiet.barShowDate
                            ? (root.barThickness <= 38 ? 10 : (root.barThickness >= 50 ? 12 : 11))
                            : (root.barThickness >= 50 ? 13 : 12)
                        font.weight: Font.Medium
                        lineHeight: 1.0
                        textFormat: Text.PlainText
                    }
                    Text {
                        id: clockDate
                        visible: Quiet.barShowDate
                        width: parent.width
                        horizontalAlignment: Text.AlignRight
                        text: Time.format("yyyy/M/d")
                        color: Quiet.barInk
                        font.pixelSize: root.barThickness <= 38 ? 10 : (root.barThickness >= 50 ? 12 : 11)
                        font.weight: Font.Medium
                        lineHeight: 1.0
                        textFormat: Text.PlainText
                    }
                }
            }
        }

        QuietButton {
            barTone: true
            width: root.btnSize
            height: root.btnSize
            highlighted: root.menuPage === "power" || root.menuPage === "logout"
            Accessible.name: Tr.tr("Power menu")
            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: "M8 1.5 V7 M4.3 4.2 A5.4 5.4 0 1 0 11.7 4.2"
                }
            }
            onClicked: root.menuRequested("power")
        }
    }
    }
    }

    component DockItem: QuietButton {
        id: app

        required property ListView view
        // Inline components do not see the window's ids.
        required property var bar
        required property int index
        required property var model
        readonly property string desktopId: model.desktopId ?? ""
        readonly property bool appRunning: Boolean(model.appRunning)
        readonly property bool appActive: Boolean(model.appActive)
        property bool reordering: false
        readonly property bool vertical: view.orientation === ListView.Vertical
        readonly property bool waiting: DesktopMenu.pendingDesktopId === desktopId || Quiet.pendingDockId === desktopId
        readonly property bool isRunning: appRunning || Quiet.windowsFor(desktopId).length > 0
        readonly property bool isActive: {
            const active = (typeof ToplevelManager !== "undefined" && ToplevelManager) ? ToplevelManager.activeToplevel : null;
            if (active && Quiet.toplevelDockId(active) === desktopId)
                return true;
            return appActive || Quiet.windowsFor(desktopId).some(tl => tl.activated);
        }
        readonly property real iconSize: bar.iconPx
        readonly property real hoverScale: 1.12
        // Qt applies the output's DPR to image-provider requests. Budget only for peak hover.
        readonly property int iconLoadSize: Math.ceil(iconSize * hoverScale)

        function clearHover(): void {
            if (app.bar.hoveredApp === app)
                app.bar.hoveredApp = null;
        }

        // Distance along the dock axis, in content coordinates.
        function along(mouse): real {
            const p = app.mapToItem(app.view, mouse.x, mouse.y);
            return app.vertical ? p.y + app.view.contentY : p.x + app.view.contentX;
        }

        barTone: true
        width: bar.itemWidth
        height: bar.itemHeight
        padding: 0
        z: reordering ? 10 : 0
        down: dragArea.pressed && (dragArea.pressedButtons & Qt.LeftButton) && !reordering
        highlighted: reordering || isActive
        Accessible.name: Quiet.title(desktopId)
        Accessible.description: waiting ? Tr.tr("Waiting for Yu OS") : ""
        onHoveredChanged: {
            if (hovered && !reordering)
                app.bar.hoveredApp = app;
            else
                clearHover();
        }
        ListView.onPooled: clearHover()

        contentItem: Item {
            Image {
                anchors.centerIn: parent
                width: app.iconSize
                height: app.iconSize
                sourceSize: Qt.size(app.iconLoadSize, app.iconLoadSize)
                source: Quiet.icon(app.desktopId)
                fillMode: Image.PreserveAspectFit
                asynchronous: true
                scale: app.reordering ? 1.16 : app.down ? 0.94 : app.hovered && !app.view.moving ? app.hoverScale : 1

                Behavior on scale {
                    Anim { type: Anim.FastEffects }
                }
            }

            Rectangle {
                readonly property real length: app.highlighted ? 16 : app.waiting ? 8 : 6

                z: 2
                x: !app.vertical ? (parent.width - width) / 2
                    : Quiet.barPosition === "left" ? 0 : parent.width - width
                y: app.vertical ? (parent.height - height) / 2 : parent.height - height
                width: app.vertical ? 3 : length
                height: app.vertical ? length : 3
                radius: 1.5
                color: app.highlighted ? Quiet.barAccent : app.waiting ? "transparent" : Quiet.barInk
                opacity: app.highlighted || app.waiting ? 1.0 : 0.62
                border.color: Quiet.barAccent
                border.width: app.waiting && !app.highlighted ? 1 : 0
                visible: app.isRunning || app.waiting

                Behavior on width {
                    Anim { type: Anim.FastEffects }
                }
                Behavior on height {
                    Anim { type: Anim.FastEffects }
                }
            }
        }

        MouseArea {
            id: dragArea

            property real pressPos: 0
            property bool moved: false

            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.RightButton
            pressAndHoldInterval: 220

            onPressed: mouse => {
                if (mouse.button === Qt.RightButton) {
                    app.clearHover();
                    const p = app.mapToItem(null, 0, 0);
                    app.bar.pinMenuRequested(app.desktopId, app.vertical ? p.y : p.x);
                    return;
                }
                pressPos = app.along(mouse);
                moved = false;
                app.reordering = false;
            }

            onPressAndHold: mouse => {
                if (mouse.button === Qt.LeftButton) {
                    app.clearHover();
                    app.reordering = true;
                    Quiet.reordering = true;
                    app.view.interactive = false;
                }
            }

            onPositionChanged: mouse => {
                if (!(dragArea.pressedButtons & Qt.LeftButton))
                    return;
                const pos = app.along(mouse);
                if (!app.reordering && Math.abs(pos - dragArea.pressPos) > 7) {
                    app.clearHover();
                    app.reordering = true;
                    Quiet.reordering = true;
                    app.view.interactive = false;
                }
                if (app.reordering) {
                    const step = app.bar.itemStep;
                    const target = Math.max(0, Math.min(app.view.count - 1, Math.floor(pos / step)));
                    if (target !== app.index) {
                        Quiet.moveItem(app.index, target);
                        dragArea.moved = true;
                    }
                }
            }

            onReleased: mouse => {
                if (mouse.button !== Qt.LeftButton)
                    return;
                app.view.interactive = true;
                if (app.reordering || dragArea.moved) {
                    app.reordering = false;
                    Quiet.reordering = false;
                    Quiet.commitOrder(app.desktopId);
                } else if (dragArea.containsMouse) {
                    app.clearHover();
                    app.bar.launched();
                    Quiet.activate(app.desktopId);
                }
                dragArea.moved = false;
            }

            onCanceled: {
                app.view.interactive = true;
                if (app.reordering || dragArea.moved) {
                    app.reordering = false;
                    Quiet.reordering = false;
                    Quiet.commitOrder(app.desktopId);
                }
                dragArea.moved = false;
            }
        }
    }

    component AgentLogo: Item {
        id: mark

        readonly property string phase: Quiet.agentVoicePhase
        readonly property bool active: phase !== "idle"
        property real bar0: 1.0
        property real bar1: 1.0
        property real bar2: 1.0
        property real smoothEnergy: 0.0
        property real dotScale: 1.0
        property real haloAlpha: 0.0
        property real elapsed: 0.0
        property bool returning: false

        onActiveChanged: {
            if (active) {
                returning = false;
            } else {
                returning = true;
            }
        }

        FrameAnimation {
            running: mark.active || mark.returning
            onTriggered: {
                const dt = Math.min(0.05, Math.max(0.001, frameTime));
                mark.elapsed += dt;
                const t = mark.elapsed;
                const targetE = mark.phase === "listening" ? Math.min(1.0, Quiet.agentVoicePeak * 2.6) : 0.0;
                const blend = Math.min(1.0, dt * 15.0);
                mark.smoothEnergy += (targetE - mark.smoothEnergy) * blend;
                const e = mark.smoothEnergy;

                let t0 = 1.0;
                let t1 = 1.0;
                let t2 = 1.0;
                let td = 1.0;
                let th = 0.0;

                if (mark.phase === "listening") {
                    const w0 = 0.5 + 0.5 * Math.sin(t * 6.4);
                    const w1 = 0.5 + 0.5 * Math.sin(t * 8.2 + 1.5);
                    const w2 = 0.5 + 0.5 * Math.sin(t * 5.6 + 3.0);
                    const boost = 0.72 + e * 0.28;
                    t0 = 0.26 + (0.82 * boost) * w0;
                    t1 = 0.26 + (0.98 * boost) * w1;
                    t2 = 0.26 + (1.18 * boost) * w2;
                    td = 1.06 + (0.20 + e * 0.24) * (0.5 + 0.5 * Math.sin(t * 6.0));
                    th = 0.14 + e * 0.14;
                } else if (mark.phase === "thinking") {
                    t0 = 0.30 + 0.72 * (0.5 + 0.5 * Math.sin(t * 5.4));
                    t1 = 0.30 + 0.84 * (0.5 + 0.5 * Math.sin(t * 5.4 - 1.15));
                    t2 = 0.30 + 0.96 * (0.5 + 0.5 * Math.sin(t * 5.4 - 2.30));
                    td = 1.0 + 0.18 * (0.5 + 0.5 * Math.sin(t * 4.2));
                    th = 0.10 + 0.05 * (0.5 + 0.5 * Math.sin(t * 4.2));
                } else if (mark.phase === "speaking") {
                    const p0 = (t / 0.9) % 1.0;
                    const p1 = ((t + 0.25) / 0.7) % 1.0;
                    const p2 = ((t + 0.5) / 1.1) % 1.0;
                    t0 = 1.0 - 0.32 * (1.0 - Math.cos(Math.PI * 2 * p0));
                    t1 = 1.0 - 0.34 * (1.0 - Math.cos(Math.PI * 2 * p1));
                    t2 = 1.0 - 0.36 * (1.0 - Math.cos(Math.PI * 2 * p2));
                    td = 1.0 + 0.12 * (0.5 + 0.5 * Math.sin(t * 5.0));
                    th = 0.09;
                }

                const k = Math.min(1.0, dt * (mark.active ? 18.0 : 12.0));
                mark.bar0 += (t0 - mark.bar0) * k;
                mark.bar1 += (t1 - mark.bar1) * k;
                mark.bar2 += (t2 - mark.bar2) * k;
                mark.dotScale += (td - mark.dotScale) * k;
                mark.haloAlpha += (th - mark.haloAlpha) * k;

                if (!mark.active
                    && Math.abs(1.0 - mark.bar0) < 0.005
                    && Math.abs(1.0 - mark.bar1) < 0.005
                    && Math.abs(1.0 - mark.bar2) < 0.005
                    && mark.haloAlpha < 0.005) {
                    mark.bar0 = 1.0;
                    mark.bar1 = 1.0;
                    mark.bar2 = 1.0;
                    mark.dotScale = 1.0;
                    mark.haloAlpha = 0.0;
                    mark.returning = false;
                }
            }
        }

        Rectangle {
            anchors.centerIn: parent
            width: root.btnSize - 2
            height: root.btnSize - 2
            radius: 7
            visible: mark.haloAlpha > 0.004
            color: Qt.alpha("#005CFE", mark.haloAlpha)
            border.width: 1
            border.color: Qt.alpha("#005CFE", Math.min(0.65, mark.haloAlpha * 2.4))
        }

        Item {
            anchors.centerIn: parent
            width: 24
            height: 24
            scale: root.logoScale

            Shape {
                anchors.fill: parent
                preferredRendererType: Shape.CurveRenderer

                ShapePath {
                    strokeColor: Quiet.barInk
                    strokeWidth: 2.643
                    capStyle: ShapePath.RoundCap
                    fillColor: "transparent"
                    startX: 2.822
                    startY: 20.013
                    PathLine {
                        x: 2.822 + (11.577 - 2.822) * mark.bar0
                        y: 20.013 + (3.546 - 20.013) * mark.bar0
                    }
                }
                ShapePath {
                    strokeColor: Quiet.barInk
                    strokeWidth: 2.496
                    capStyle: ShapePath.RoundCap
                    fillColor: "transparent"
                    startX: 8.990
                    startY: 20.013
                    PathLine {
                        x: 8.990 + (14.643 - 8.990) * mark.bar1
                        y: 20.013 + (9.381 - 20.013) * mark.bar1
                    }
                }
                ShapePath {
                    strokeColor: Quiet.barInk
                    strokeWidth: 2.35
                    capStyle: ShapePath.RoundCap
                    fillColor: "transparent"
                    startX: 14.864
                    startY: 20.013
                    PathLine {
                        x: 14.864 + (18.449 - 14.864) * mark.bar2
                        y: 20.013 + (13.271 - 20.013) * mark.bar2
                    }
                }
            }
            Rectangle {
                x: 19.563
                y: 18.838
                width: 2.937
                height: width
                radius: width / 2
                scale: mark.dotScale
                color: "#005CFE"
            }
        }
    }

    component StatusIcon: Shape {
        id: icon

        required property string drawing

        width: 16
        height: 16
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: Quiet.barInk
            strokeWidth: 1.4
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            fillColor: "transparent"
            PathSvg { path: icon.drawing }
        }
    }
}
