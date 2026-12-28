pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.services

// What the Dock tells about the icon under the pointer: its name, or its windows. One piece of
// glass does both, so the name grows into the windows and slides along with the pointer.
Glass {
    id: root

    required property var bar
    // Where the Dock ends, seen from this window's edge.
    property real dockEdge

    readonly property string app: bar.menuPage === "" ? bar.previewDesktopId : ""
    readonly property bool previewing: app !== "" && bar.previewWindows.length > 0
    readonly property bool shown: previewing || bar.dockTooltip !== ""
    readonly property int gap: 10
    // Where it belongs. It stays there while it fades.
    property rect goal
    property string name
    // Which of the two previews shows now; the other one is the App before it.
    property int front: 0
    // It moves only while it is in view.
    property bool settled: false

    function goalFor(wide: real, tall: real, middle: real): rect {
        const at = (span, size) => Math.round(Math.max(8, Math.min(span - size - 8, middle - size / 2)));
        const from = (span, size, near) => near ? dockEdge + gap : span - size - dockEdge - gap;
        return Quiet.barVertical
            ? Qt.rect(from(parent.width, wide, Quiet.barPosition === "left"), at(parent.height, tall), wide, tall)
            : Qt.rect(at(parent.width, wide), from(parent.height, tall, Quiet.barPosition === "top"), wide, tall);
    }

    x: left.value + (Quiet.barPosition === "left" ? -8 : Quiet.barPosition === "right" ? 8 : 0) * (1 - enter.value)
    y: top.value + (Quiet.barPosition === "top" ? -8 : Quiet.barPosition === "bottom" ? 8 : 0) * (1 - enter.value)
    width: wide.value
    height: tall.value
    radius: Math.min(height / 2, previewing ? 18 : 13)
    lift: previewing ? 0.7 : 0.3
    opacity: shown ? 1 : 0
    visible: opacity > 0

    onOpacityChanged: {
        if (opacity === 1)
            settled = true;
        else if (opacity === 0)
            settled = false;
    }
    onAppChanged: {
        if (app === "" || pages.itemAt(front)?.app === app)
            return;
        front = 1 - front;
        pages.itemAt(front).app = app;
    }

    Binding on goal {
        when: root.shown
        restoreMode: Binding.RestoreNone
        value: {
            const page = root.previewing ? pages.itemAt(root.front) : null;
            return page ? root.goalFor(page.implicitWidth + 16, page.implicitHeight + 16, root.bar.previewAnchorPos)
                : root.goalFor(Math.min(240, Math.ceil(label.implicitWidth) + 22), Math.ceil(label.implicitHeight) + 10, root.bar.dockTooltipPos);
        }
    }

    Binding on name {
        when: root.bar.dockTooltip !== ""
        restoreMode: Binding.RestoreNone
        value: root.bar.dockTooltip
    }

    Behavior on opacity {
        SequentialAnimation {
            // Between two icons the pointer is on neither.
            PauseAnimation {
                duration: root.shown ? 0 : 50
            }
            NumberAnimation {
                duration: Motion.ms(110)
                easing.type: Easing.OutCubic
            }
        }
    }

    Behavior on radius {
        NumberAnimation {
            duration: Motion.ms(200)
            easing.type: Easing.OutCubic
        }
    }

    // The four edges share one spring, so an edge that stays in place stays still.
    component Edge: Spring {
        stiffness: 340
        damping: 32
        animated: root.settled
    }

    Edge {
        id: left

        target: root.goal.x
    }

    Edge {
        id: top

        target: root.goal.y
    }

    Edge {
        id: wide

        target: root.goal.width
    }

    Edge {
        id: tall

        target: root.goal.height
    }

    Spring {
        id: enter

        target: root.shown ? 1 : 0
        damping: 30
        precision: 0.002
    }

    HoverHandler {
        enabled: root.previewing
        onHoveredChanged: root.bar.previewPopupHovered = hovered
    }

    Text {
        id: label

        anchors.centerIn: parent
        width: Math.min(implicitWidth, root.width - 16)
        text: root.name
        textFormat: Text.PlainText
        color: Quiet.ink
        font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
        font.weight: Font.Medium
        elide: Text.ElideRight
        opacity: root.previewing ? 0 : 1

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(90)
            }
        }
    }

    Repeater {
        id: pages

        model: 2

        Preview {
            required property int index

            on: root.previewing && root.front === index
            anchors.centerIn: parent
            // It grows and shrinks with the glass around it.
            scale: Math.min(1, root.width / (width + 16), root.height / (height + 16))
        }
    }

    component Preview: Item {
        id: page

        property string app
        property bool on
        readonly property var windows: Quiet.windowsFor(app).slice(0, 4)

        implicitWidth: grid.implicitWidth
        implicitHeight: grid.implicitHeight
        width: implicitWidth
        height: implicitHeight
        opacity: on ? 1 : 0
        visible: opacity > 0
        onVisibleChanged: {
            if (!visible)
                app = "";
        }

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(page.on ? 200 : 90)
                easing.type: Easing.OutCubic
            }
        }

        Glide {
            id: highlight

            radius: Quiet.tileRadius
        }

        Grid {
            id: grid

            columns: Quiet.barVertical ? 1 : 4
            spacing: 4
            move: Transition {
                NumberAnimation {
                    properties: "x,y"
                    duration: Motion.ms(240)
                    easing.type: Easing.OutCubic
                }
            }

            Repeater {
                model: ScriptModel {
                    values: page.windows
                }

                WindowCard {
                    app: page.app
                    live: page.on
                    highlight: highlight
                }
            }
        }
    }

    component WindowCard: MouseArea {
        id: card

        required property var modelData
        required property string app
        required property bool live
        required property Glide highlight

        readonly property bool locked: AppLock.isLocked(app)
        readonly property size shape: {
            const window = Hypr.toplevels.values.find(w => w.title === modelData.title && w.lastIpcObject.class === modelData.appId);
            const [w, h] = view.hasContent ? [view.sourceSize.width, view.sourceSize.height] : window?.lastIpcObject.size ?? [16, 9];
            const fit = Math.min(192 / Math.max(1, w), 108 / Math.max(1, h));
            return Qt.size(Math.round(w * fit), Math.round(h * fit));
        }

        width: Math.max(112, shape.width) + 16
        height: 150
        enabled: live
        onClicked: {
            const window = modelData;
            const desktopId = app;
            root.bar.closePreview();
            root.bar.launched();
            if (root.bar.genieOverlay?.restoreDesktopApp(desktopId, root.bar.iconRectFor(desktopId)))
                return;
            Quiet.activateToplevel(window, desktopId);
        }

        HoverHandler {
            id: hover

            onHoveredChanged: card.highlight.hover(card, hovered)
        }

        Image {
            id: icon

            x: 10
            y: 9
            width: 16
            height: 16
            sourceSize: Qt.size(32, 32)
            source: Quiet.icon(card.app)
            fillMode: Image.PreserveAspectFit
            asynchronous: true
        }

        Text {
            anchors.left: icon.right
            anchors.leftMargin: 7
            anchors.right: hover.hovered ? close.left : parent.right
            anchors.rightMargin: hover.hovered ? 2 : 10
            anchors.verticalCenter: icon.verticalCenter
            text: !card.locked && card.modelData.title || Quiet.title(card.app)
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: card.modelData.activated ? Font.DemiBold : Font.Normal
            elide: Text.ElideRight
        }

        MouseArea {
            id: close

            anchors.right: parent.right
            anchors.rightMargin: 6
            anchors.verticalCenter: icon.verticalCenter
            width: 22
            height: 22
            hoverEnabled: true
            opacity: hover.hovered ? 1 : 0
            Accessible.role: Accessible.Button
            Accessible.name: Tr.tr("Close")
            onClicked: card.modelData.close()

            Behavior on opacity {
                NumberAnimation {
                    duration: Motion.ms(110)
                }
            }

            Rectangle {
                anchors.fill: parent
                radius: width / 2
                color: close.pressed ? Quiet.pressed : close.containsMouse ? Quiet.selected : "transparent"
            }

            ControlIcon {
                anchors.centerIn: parent
                size: 12
                weight: 1.8
                drawing: "M4 4 L12 12 M12 4 L4 12"
            }
        }

        Item {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: 8
            height: 108

            Image {
                anchors.centerIn: parent
                width: 40
                height: 40
                sourceSize: Qt.size(80, 80)
                source: Quiet.icon(card.app)
                fillMode: Image.PreserveAspectFit
                asynchronous: true
                opacity: 1 - picture.opacity
            }

            ClippingRectangle {
                id: picture

                anchors.centerIn: parent
                width: card.shape.width
                height: card.shape.height
                radius: 7
                color: "transparent"
                opacity: view.hasContent ? 1 : 0
                border.width: 1
                border.color: Quiet.line

                Behavior on opacity {
                    NumberAnimation {
                        duration: Motion.ms(140)
                    }
                }

                ScreencopyView {
                    id: view

                    anchors.fill: parent
                    captureSource: card.locked ? null : card.modelData
                    live: card.live
                    paintCursor: false
                }
            }
        }
    }
}
