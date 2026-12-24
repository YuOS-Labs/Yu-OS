import QtQuick
import qs.services

// The Dock's glass for everything that floats. The window blurs what lies behind it
// and leaves room around it for the shadow.
Item {
    id: root

    property real radius: Quiet.panelRadius
    // 1 for a panel, less for small things that float closer to what they cover.
    property real lift: 1
    // Glass that lies on top of this one, in its coordinates. It would show through otherwise.
    property rect hole
    property real holeRadius
    // An edge it comes out of like a drop, in its coordinates, and how far the two still cling
    // together: positive when that edge is above, negative when it is below.
    property real pool
    property real cling

    ShaderEffect {
        readonly property real uPad: Math.ceil(10 + 30 * root.lift)
        readonly property real uRadius: root.radius
        readonly property real uLight: Quiet.light ? 1 : 0
        readonly property real uLift: root.lift
        readonly property vector2d uSize: Qt.vector2d(width, height)
        // A colour would arrive multiplied by its alpha.
        readonly property vector4d uTint: Qt.vector4d(Quiet.glass.r, Quiet.glass.g, Quiet.glass.b, Quiet.glass.a)
        readonly property vector4d uHole: Qt.vector4d(root.hole.x + (root.hole.width - root.width) / 2,
            root.hole.y + (root.hole.height - root.height) / 2, root.hole.width / 2, root.hole.height / 2)
        readonly property real uHoleRadius: root.holeRadius
        readonly property vector2d uPool: Qt.vector2d(root.pool - root.height / 2, root.cling)

        anchors.fill: parent
        anchors.margins: -uPad
        fragmentShader: Qt.resolvedUrl("../assets/shaders/glass_panel.frag.qsb")
    }
}
