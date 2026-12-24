import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Hyprland
import Quickshell.Wayland
import qs.components
import qs.services

// A menu that opens at the pointer, above the windows, and grows from there.
StyledWindow {
    id: root

    property bool shown: false
    property int menuWidth: 208
    // The highlight that glides from row to row.
    readonly property alias highlight: glide
    default property alias rows: list.data

    readonly property int menuHeight: list.implicitHeight + 2 * Quiet.menuPadding
    property point at
    // The side of the pointer it opens to, where there is room.
    readonly property bool leftward: at.x + menuWidth > width - 8
    readonly property bool upward: at.y + menuHeight > height - 8
    property real reveal: shown ? 1 : 0

    function open(x: real, y: real): void {
        at = Qt.point(x, y);
        glide.row = null;
        shown = true;
        keys.forceActiveFocus();
    }

    function close(): void {
        shown = false;
    }

    name: "yuos-pointer-menu"
    visible: shown || reveal > 0
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.exclusionMode: ExclusionMode.Ignore
    WlrLayershell.keyboardFocus: shown ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        x: Math.round(card.x + (root.leftward ? card.width * (1 - card.scale) : 0))
        y: Math.round(card.y + (root.upward ? card.height * (1 - card.scale) : 0))
        width: root.reveal > 0.08 ? Math.round(card.width * card.scale) : 0
        height: root.reveal > 0.08 ? Math.round(card.height * card.scale) : 0
        radius: card.radius
    }

    mask: Region {
        width: root.shown ? root.width : 0
        height: root.shown ? root.height : 0
    }

    Behavior on reveal {
        NumberAnimation {
            duration: Motion.ms(110)
            easing.type: Easing.OutCubic
        }
    }

    Spring {
        id: grow

        target: root.shown ? 1 : 0
        stiffness: 480
        damping: 34
        precision: 0.002
    }

    HyprlandFocusGrab {
        active: root.shown
        windows: [root]
        onCleared: root.close()
    }

    Item {
        id: keys

        focus: true
        Keys.onEscapePressed: root.close()
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.AllButtons
        onPressed: root.close()
    }

    Glass {
        id: card

        x: Math.round(root.leftward ? root.at.x - width : root.at.x)
        y: Math.round(root.upward ? Math.max(8, root.at.y - height) : root.at.y)
        width: root.menuWidth
        height: root.menuHeight
        radius: Quiet.menuRadius
        lift: 0.6
        opacity: root.reveal
        scale: 0.86 + 0.14 * grow.value
        transformOrigin: root.upward ? (root.leftward ? Item.BottomRight : Item.BottomLeft)
            : root.leftward ? Item.TopRight : Item.TopLeft

        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
        }

        Item {
            anchors.fill: parent
            anchors.margins: Quiet.menuPadding

            Glide {
                id: glide
            }

            ColumnLayout {
                id: list

                width: parent.width
                spacing: 0
            }
        }
    }
}
