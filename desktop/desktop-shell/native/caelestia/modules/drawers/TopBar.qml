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
    signal launched()

    property string menuPage
    property Item hoveredApp
    readonly property bool isVertical: Quiet.barVertical
    readonly property string dockTooltip: {
        if (!hoveredApp || hoverDelay.running || dock.moving)
            return "";
        const { name, description } = hoveredApp.Accessible;
        return description ? `${name} \u00b7 ${description}` : name;
    }
    readonly property real dockTooltipX: hoveredApp
        ? leading.x + dock.x + hoveredApp.x - dock.contentX + hoveredApp.width / 2 : 0

    onHoveredAppChanged: hoveredApp ? hoverDelay.restart() : hoverDelay.stop()

    Timer {
        id: hoverDelay
        interval: 450
    }

    name: "yuos-top-bar"
    anchors {
        top: Quiet.barPosition !== "bottom"
        bottom: Quiet.barPosition !== "top"
        left: Quiet.barPosition !== "right"
        right: Quiet.barPosition !== "left"
    }
    implicitWidth: isVertical ? 54 : (screen ? screen.width : 1280)
    implicitHeight: isVertical ? (screen ? screen.height : 800) : 48
    exclusiveZone: isVertical ? implicitWidth : implicitHeight
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    QuietSurface {
        id: barSurface
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.leftMargin: root.isVertical ? (Quiet.barPosition === "left" ? 6 : 4) : 10
        anchors.rightMargin: root.isVertical ? (Quiet.barPosition === "right" ? 6 : 4) : 10
        anchors.topMargin: root.isVertical ? 10 : (Quiet.barPosition === "top" ? 6 : 4)
        anchors.bottomMargin: root.isVertical ? 10 : (Quiet.barPosition === "bottom" ? 6 : 4)
        radius: 12
        border.width: 1
        border.color: Quiet.floatingLine
    }

    Column {
        id: verticalLeading
        visible: root.isVertical
        anchors.top: barSurface.top
        anchors.topMargin: 6
        anchors.horizontalCenter: barSurface.horizontalCenter
        spacing: 6

        QuietButton {
            width: 34
            height: 34
            anchors.horizontalCenter: parent.horizontalCenter
            Accessible.name: Tr.tr("Yu Agent")
            onClicked: {
                root.launched();
                Quiet.activate(DesktopMenu.agent);
            }

            contentItem: Item {
                Shape {
                    anchors.centerIn: parent
                    width: 24
                    height: 24
                    preferredRendererType: Shape.CurveRenderer

                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.643
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M11.577 3.546 2.822 20.013" }
                    }
                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.496
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M14.643 9.381 8.990 20.013" }
                    }
                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.35
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M18.449 13.271 14.864 20.013" }
                    }
                }
                Rectangle {
                    x: (parent.width - 24) / 2 + 19.563
                    y: (parent.height - 24) / 2 + 18.838
                    width: 2.937
                    height: width
                    radius: width / 2
                    color: "#005CFE"
                }
            }
        }

        Column {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 5
            topPadding: 2
            bottomPadding: 2

            Repeater {
                model: [1, 2, 3, 4, 5]

                delegate: Item {
                    id: vWsPill
                    required property int modelData
                    readonly property bool active: Hypr.activeWsId === modelData
                    readonly property bool occupied: Hypr.workspaces.values.some(
                        ws => ws.id === modelData && ws.toplevels.values.length > 0
                    )

                    width: 20
                    height: vPillRect.height

                    Rectangle {
                        id: vPillRect
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: 8
                        height: vWsPill.active ? 20 : 8
                        radius: 4
                        color: vWsPill.active ? Quiet.accent : (vWsPill.occupied ? Quiet.ink : Quiet.dim)
                        opacity: vWsPill.active ? 1 : (vWsPill.occupied ? 0.65 : 0.35)
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: Hypr.focusWorkspace(vWsPill.modelData)
                    }
                }
            }
        }

        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 20
            height: 1
            color: Quiet.line
        }

        ListView {
            id: vDock
            width: 36
            height: Math.min(Math.max(0, count * 38 - 3), Math.max(0, barSurface.height - 290))
            orientation: ListView.Vertical
            boundsBehavior: Flickable.StopAtBounds
            spacing: 4
            clip: true
            model: Quiet.dock

            delegate: QuietButton {
                id: vApp

                required property string desktopId
                required property bool appRunning
                required property string focusedOutput
                readonly property bool waiting: DesktopMenu.pendingDesktopId === desktopId || Quiet.pendingDockId === desktopId
                width: 35
                height: 34
                padding: 3
                highlighted: focusedOutput !== "" && focusedOutput === root.screen?.name
                onClicked: {
                    root.launched();
                    Quiet.activate(desktopId);
                }
                contentItem: Item {
                    Image {
                        anchors.verticalCenter: parent.verticalCenter
                        x: Quiet.barPosition === "left" ? 1 : parent.width - width - 1
                        width: 24
                        height: 24
                        sourceSize: Qt.size(28, 28)
                        source: Quiet.icon(vApp.desktopId)
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                    }

                    Rectangle {
                        anchors.verticalCenter: parent.verticalCenter
                        x: Quiet.barPosition === "left" ? parent.width - width : 0
                        width: 3
                        height: vApp.highlighted ? 12 : vApp.waiting ? 8 : 4
                        radius: width / 2
                        color: vApp.highlighted ? Quiet.accent : vApp.waiting ? "transparent" : Quiet.dim
                        border.color: Quiet.accent
                        border.width: vApp.waiting && !vApp.highlighted ? 1 : 0
                        visible: vApp.appRunning || vApp.waiting

                        Behavior on height {
                            Anim { type: Anim.FastEffects }
                        }
                    }
                }
            }
        }
    }

    Column {
        id: verticalStatus
        visible: root.isVertical
        anchors.bottom: barSurface.bottom
        anchors.bottomMargin: 6
        anchors.horizontalCenter: barSurface.horizontalCenter
        spacing: 6

        QuietButton {
            width: 36
            height: 32
            padding: 2
            text: Time.format("hh:mm")
            font.pixelSize: 10
            font.weight: Font.DemiBold
            highlighted: root.menuPage === "overview"
            onClicked: root.menuRequested("overview")
        }

        QuietButton {
            width: 34
            height: 34
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "notifications"
            onClicked: root.menuRequested("notifications")
            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: "M8 2.2 C5.6 2.2 4 4 4 6.5 V10 L2.6 11.6 H13.4 L12 10 V6.5 C12 4 10.4 2.2 8 2.2 Z M6.6 13.2 A1.5 1.5 0 0 0 9.4 13.2"
                }
            }
        }

        QuietButton {
            width: 34
            height: 34
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "control"
            onClicked: root.menuRequested("control")
            contentItem: Item {
                StatusIcon {
                    anchors.centerIn: parent
                    drawing: "M1.8 5.4 Q8 0.2 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                }
            }
        }

        QuietButton {
            width: 34
            height: 34
            anchors.horizontalCenter: parent.horizontalCenter
            highlighted: root.menuPage === "power" || root.menuPage === "logout"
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

        anchors.left: barSurface.left
        anchors.leftMargin: 6
        anchors.verticalCenter: barSurface.verticalCenter
        height: 34
        spacing: 5

        QuietButton {
            width: 34
            height: 34
            objectName: "taskbarLogo"
            Accessible.name: Tr.tr("Yu Agent")
            onClicked: {
                root.launched();
                Quiet.activate(DesktopMenu.agent);
            }

            contentItem: Item {
                Shape {
                    anchors.centerIn: parent
                    width: 24
                    height: 24
                    preferredRendererType: Shape.CurveRenderer

                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.643
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M11.577 3.546 2.822 20.013" }
                    }
                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.496
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M14.643 9.381 8.990 20.013" }
                    }
                    ShapePath {
                        strokeColor: Quiet.ink
                        strokeWidth: 2.35
                        capStyle: ShapePath.RoundCap
                        fillColor: "transparent"
                        PathSvg { path: "M18.449 13.271 14.864 20.013" }
                    }
                }
                Rectangle {
                    x: (parent.width - 24) / 2 + 19.563
                    y: (parent.height - 24) / 2 + 18.838
                    width: 2.937
                    height: width
                    radius: width / 2
                    color: "#005CFE"
                }
            }
        }

        Row {
            id: workspacesRow
            anchors.verticalCenter: parent.verticalCenter
            spacing: 5
            leftPadding: 4
            rightPadding: 4

            Repeater {
                model: [1, 2, 3, 4, 5]

                delegate: Item {
                    id: wsPill
                    required property int modelData
                    readonly property bool active: Hypr.activeWsId === modelData
                    readonly property bool occupied: Hypr.workspaces.values.some(
                        ws => ws.id === modelData && ws.toplevels.values.length > 0
                    )

                    width: pillRect.width
                    height: 20

                    Rectangle {
                        id: pillRect
                        anchors.verticalCenter: parent.verticalCenter
                        width: wsPill.active ? 22 : 8
                        height: 8
                        radius: 4
                        color: wsPill.active ? Quiet.accent : (wsPill.occupied ? Quiet.ink : Quiet.dim)
                        opacity: wsPill.active ? 1 : (wsPill.occupied ? 0.65 : 0.35)

                        Behavior on width {
                            Anim { type: Anim.FastEffects }
                        }
                        Behavior on color {
                            ColorAnimation { duration: 150 }
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: Hypr.focusWorkspace(wsPill.modelData)
                    }
                }
            }
        }

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: 1
            height: 20
            color: Quiet.line
        }

        ListView {
            id: dock

            width: Math.min(Math.max(0, count * 38 - 3),
                Math.max(0, centerHub.x - leading.x - workspacesRow.width - 70))
            height: 34
            orientation: ListView.Horizontal
            boundsBehavior: Flickable.StopAtBounds
            spacing: 3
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

            delegate: QuietButton {
                id: app

                required property int index
                required property string desktopId
                required property bool appRunning
                required property string focusedOutput
                property bool reordering: false
                readonly property bool waiting: DesktopMenu.pendingDesktopId === desktopId || Quiet.pendingDockId === desktopId
                readonly property real iconSize: 24
                readonly property real hoverScale: 1.12
                // Qt applies the output's DPR to image-provider requests. Budget only for peak hover.
                readonly property int iconLoadSize: Math.ceil(iconSize * hoverScale)

                width: 35
                height: 34
                padding: 3
                z: reordering ? 10 : 0
                down: dragArea.pressed && (dragArea.pressedButtons & Qt.LeftButton) && !reordering
                highlighted: reordering || (focusedOutput !== "" && focusedOutput === root.screen?.name)
                Accessible.name: Quiet.title(desktopId)
                Accessible.description: waiting ? Tr.tr("Waiting for Yu OS") : ""
                onHoveredChanged: {
                    if (hovered && !reordering)
                        root.hoveredApp = app;
                    else
                        clearHover();
                }
                ListView.onPooled: clearHover()

                function clearHover(): void {
                    if (root.hoveredApp === app)
                        root.hoveredApp = null;
                }

                contentItem: Item {
                    Image {
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: Quiet.barPosition === "bottom" ? parent.height - height - 1 : 1
                        width: app.iconSize
                        height: app.iconSize
                        sourceSize: Qt.size(app.iconLoadSize, app.iconLoadSize)
                        source: Quiet.icon(app.desktopId)
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        scale: app.reordering ? 1.16 : app.down ? 0.94 : app.hovered && !dock.moving ? app.hoverScale : 1

                        Behavior on scale {
                            Anim { type: Anim.FastEffects }
                        }
                    }

                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: Quiet.barPosition === "bottom" ? 0 : parent.height - height
                        width: app.highlighted ? 12 : app.waiting ? 8 : 4
                        height: 3
                        radius: height / 2
                        color: app.highlighted ? Quiet.accent : app.waiting ? "transparent" : Quiet.dim
                        border.color: Quiet.accent
                        border.width: app.waiting && !app.highlighted ? 1 : 0
                        visible: app.appRunning || app.waiting

                        Behavior on width {
                            Anim { type: Anim.FastEffects }
                        }
                    }
                }

                MouseArea {
                    id: dragArea

                    property real pressX: 0
                    property bool moved: false

                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    pressAndHoldInterval: 220

                    onPressed: mouse => {
                        if (mouse.button === Qt.RightButton) {
                            app.clearHover();
                            root.pinMenuRequested(app.desktopId, app.mapToItem(leading, 0, 0).x + leading.x);
                            return;
                        }
                        pressX = app.mapToItem(dock, mouse.x, mouse.y).x + dock.contentX;
                        moved = false;
                        app.reordering = false;
                    }

                    onPressAndHold: mouse => {
                        if (mouse.button === Qt.LeftButton) {
                            app.clearHover();
                            app.reordering = true;
                            Quiet.reordering = true;
                            dock.interactive = false;
                        }
                    }

                    onPositionChanged: mouse => {
                        if (!(dragArea.pressedButtons & Qt.LeftButton))
                            return;
                        const xInDock = app.mapToItem(dock, mouse.x, mouse.y).x + dock.contentX;
                        if (!app.reordering && Math.abs(xInDock - dragArea.pressX) > 7) {
                            app.clearHover();
                            app.reordering = true;
                            Quiet.reordering = true;
                            dock.interactive = false;
                        }
                        if (app.reordering) {
                            const target = Math.max(0, Math.min(dock.count - 1, Math.floor(xInDock / 38)));
                            if (target !== app.index) {
                                Quiet.moveItem(app.index, target);
                                dragArea.moved = true;
                            }
                        }
                    }

                    onReleased: mouse => {
                        if (mouse.button !== Qt.LeftButton)
                            return;
                        dock.interactive = true;
                        if (app.reordering || dragArea.moved) {
                            app.reordering = false;
                            Quiet.reordering = false;
                            Quiet.commitOrder(app.desktopId);
                        } else if (dragArea.containsMouse) {
                            app.clearHover();
                            root.launched();
                            Quiet.activate(app.desktopId);
                        }
                        dragArea.moved = false;
                    }

                    onCanceled: {
                        dock.interactive = true;
                        if (app.reordering || dragArea.moved) {
                            app.reordering = false;
                            Quiet.reordering = false;
                            Quiet.commitOrder(app.desktopId);
                        }
                        dragArea.moved = false;
                    }
                }
            }
        }

    }

    Row {
        id: centerHub
        visible: !root.isVertical
        anchors.centerIn: barSurface
        height: 32
        spacing: 6

        QuietButton {
            height: 32
            leftPadding: 12
            rightPadding: 12
            text: Time.format("MM-dd  hh:mm")
            font.weight: Font.DemiBold
            highlighted: root.menuPage === "overview"
            Accessible.name: Tr.tr("Desktop overview")
            onClicked: root.menuRequested("overview")
        }

        QuietButton {
            visible: Players.active !== null
            height: 32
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
                            color: Quiet.accent
                            Behavior on height { Anim { type: Anim.FastEffects } }
                        }
                    }
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(140, implicitWidth)
                    text: Players.active?.trackTitle || Players.active?.identity || ""
                    color: Quiet.ink
                    font.pixelSize: 12
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }
            }
        }
    }

    Row {
        id: status
        visible: !root.isVertical

        anchors.right: barSurface.right
        anchors.rightMargin: 6
        anchors.verticalCenter: barSurface.verticalCenter
        height: 34
        spacing: 4

        QuietButton {
            width: Notifs.notClosed.length > 0 ? 48 : 34
            height: 34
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
                        visible: Notifs.notClosed.length > 0
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.max(16, badgeCount.implicitWidth + 8)
                        height: 16
                        radius: 8
                        color: Quiet.accent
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
            width: UPower.displayDevice.isLaptopBattery ? 124 : 74
            height: 34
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
                        anchors.verticalCenter: parent.verticalCenter
                        visible: UPower.displayDevice.isLaptopBattery
                        width: 18
                        height: 11

                        Rectangle {
                            anchors.left: parent.left
                            anchors.verticalCenter: parent.verticalCenter
                            width: 15
                            height: 10
                            radius: 2.5
                            color: "transparent"
                            border.width: 1.2
                            border.color: Quiet.ink

                            Rectangle {
                                x: 2
                                y: 2
                                width: Math.max(2, Math.round(UPower.displayDevice.percentage * 10))
                                height: 6
                                radius: 1.2
                                color: UPower.displayDevice.state === UPowerDeviceState.Charging
                                    ? "#32d74b"
                                    : (UPower.displayDevice.percentage < 0.2 ? "#ff453a" : Quiet.ink)
                            }
                        }
                        Rectangle {
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            width: 1.8
                            height: 4
                            radius: 0.9
                            color: Quiet.ink
                        }
                    }
                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        text: UPower.displayDevice.isLaptopBattery
                            ? `${Math.round(UPower.displayDevice.percentage * 100)}%` : ""
                        visible: text.length > 0
                        color: Quiet.ink
                        font.pixelSize: 11
                        font.weight: Font.Medium
                    }
                }
            }
        }

        QuietButton {
            width: 34
            height: 34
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

    component StatusIcon: Shape {
        id: icon

        required property string drawing

        width: 16
        height: 16
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: Quiet.ink
            strokeWidth: 1.4
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            fillColor: "transparent"
            PathSvg { path: icon.drawing }
        }
    }
}
