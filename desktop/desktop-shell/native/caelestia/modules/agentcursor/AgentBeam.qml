import QtQuick
import Quickshell
import qs.components
import qs.services

// Marks a window the Agent works in. The light follows the window and stays below the ones on
// top of it.
Item {
    id: root

    required property ShellScreen screen
    required property string windowId
    required property bool on

    readonly property var windows: Hypr.toplevels.values
    readonly property var monitor: Hypr.monitorFor(screen)
    // The Shell knows a window as "session:number", the compositor by its number.
    readonly property int index: windows.findIndex(w => `${w.identifier}`.split(":").pop() === windowId)
    readonly property var target: here(windows[index]) ? windows[index] : null
    readonly property rect box: target ? boxOf(target) : last
    property rect last

    signal gone

    function here(window: var): bool {
        const workspace = window?.workspace;
        return Boolean(workspace) && window.monitor === monitor && !workspace.selector.startsWith("special:minimized")
            && (workspace === monitor.activeWorkspace || workspace.selector.startsWith("special:"));
    }

    function boxOf(window: var): rect {
        const { at, size } = window.lastIpcObject;
        return Qt.rect(at[0] - screen.x, at[1] - screen.y, size[0], size[1]);
    }

    onBoxChanged: {
        if (target)
            last = box;
    }

    // Moving with the window would trail behind it.
    x: box.x - light.uPad
    y: box.y - light.uPad
    width: box.width + 2 * light.uPad
    height: box.height + 2 * light.uPad
    opacity: on && target !== null ? 1 : 0
    visible: opacity > 0
    onVisibleChanged: {
        if (!visible && !on)
            gone();
    }

    Behavior on opacity {
        NumberAnimation {
            duration: Motion.ms(320)
            easing.type: Easing.InOutQuad
        }
    }

    ShaderEffect {
        id: light

        readonly property real uPad: 34
        readonly property real uRadius: 12
        readonly property vector2d uSize: Qt.vector2d(width, height)
        readonly property var over: root.index < 0 ? [] : root.windows.slice(root.index + 1)
            .filter(w => root.here(w)).map(root.boxOf)
        readonly property vector4d uOver0: area(0)
        readonly property vector4d uOver1: area(1)
        readonly property vector4d uOver2: area(2)
        readonly property vector4d uOver3: area(3)
        property real uHead: 0.2

        function area(i: int): vector4d {
            const box = over[i];
            return box ? Qt.vector4d(box.x - root.x, box.y - root.y, box.width, box.height) : Qt.vector4d(0, 0, 0, 0);
        }

        anchors.fill: parent
        fragmentShader: Qt.resolvedUrl("../../assets/shaders/beam.frag.qsb")

        NumberAnimation on uHead {
            running: root.visible && !Motion.reduced
            loops: Animation.Infinite
            from: 0.2
            to: 1.2
            duration: 3600
        }
    }
}
