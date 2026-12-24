import QtQuick
import qs.services

// What every widget face shares: its size class, its corner and its text colours.
Item {
    property string size: "small"
    property real radius: 24
    property var entry: null
    property var info: null
    property color ink: Quiet.ink
    property color dim: Quiet.dim
    readonly property bool wide: size !== "small"
    readonly property string numerals: "Google Sans Flex"
}
