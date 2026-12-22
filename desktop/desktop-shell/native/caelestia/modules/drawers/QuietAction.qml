import QtQuick
import QtQuick.Layouts
import qs.services

// Colored like the control center's tiles.
QuietButton {
    id: root

    Layout.fillWidth: true
    Layout.preferredWidth: 1
    font.weight: Font.Medium
    contentItem: Text {
        text: root.text
        textFormat: Text.PlainText
        color: root.highlighted ? "#ffffff" : Quiet.ink
        font: root.font
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    background: Rectangle {
        implicitHeight: 34
        radius: 10
        color: root.highlighted ? Quiet.accent : (root.hovered ? Quiet.selected : Quiet.field)
        border.width: root.highlighted ? 0 : 1
        border.color: Quiet.line
    }
}
