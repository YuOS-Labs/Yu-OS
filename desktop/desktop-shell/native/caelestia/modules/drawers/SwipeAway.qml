import QtQuick
import qs.components

// Something that can be thrown off the edge of the screen, by dragging it or with two
// fingers on a touchpad.
Item {
    id: root

    // 1 leaves to the right, -1 to the left.
    property int outward: 1
    property bool gone: false
    property bool out: false
    readonly property alias offset: slide.value
    readonly property bool moving: drag.active || slide.running
    property real pulled: 0
    default property alias content: holder.data

    // It is out of sight and can be removed.
    signal departed

    function leave(): void {
        gone = true;
    }

    function pull(distance: real): void {
        const out = distance * outward;
        // It gives a little the wrong way.
        pulled = (out > 0 ? out : -26 * (1 - 1 / (1 - out / 90))) * outward;
    }

    function release(speed: real): void {
        if (pulled * outward > 90 || speed * outward > 600)
            gone = true;
        pulled = 0;
    }

    onOffsetChanged: {
        if (gone && !out && offset * outward > width + 20) {
            out = true;
            departed();
        }
    }

    Spring {
        id: slide

        target: root.gone ? root.outward * (root.width + 60) : root.pulled
        stiffness: root.gone ? 170 : 420
        damping: root.gone ? 26 : 30
        animated: !drag.active && !fingers.active
    }

    DragHandler {
        id: drag

        target: null
        yAxis.enabled: false
        dragThreshold: 6
        onTranslationChanged: {
            if (active)
                root.pull(activeTranslation.x);
        }
        onActiveChanged: {
            if (active)
                return;
            slide.velocity = centroid.velocity.x;
            root.release(centroid.velocity.x);
        }
    }

    WheelHandler {
        id: fingers

        property real travelled: 0
        property bool active: false

        orientation: Qt.Horizontal
        acceptedDevices: PointerDevice.TouchPad | PointerDevice.Mouse
        onWheel: event => {
            active = true;
            travelled += event.pixelDelta.x || event.angleDelta.x / 2;
            root.pull(travelled);
            lifted.restart();
        }
    }

    Timer {
        id: lifted

        interval: 90
        onTriggered: {
            fingers.active = false;
            fingers.travelled = 0;
            root.release(0);
        }
    }

    Item {
        id: holder

        x: slide.value
        width: parent.width
        height: parent.height
        opacity: 1 - Math.min(1, Math.max(0, slide.value * root.outward) / Math.max(1, root.width)) * 0.9
    }
}
