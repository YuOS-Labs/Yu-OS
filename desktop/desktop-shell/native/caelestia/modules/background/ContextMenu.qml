pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import qs.services

Item {
    id: root

    signal triggered(string action)

    property var items: []

    width: 220
    height: menuColumn.implicitHeight + 10

    RectangularShadow {
        anchors.fill: surface
        radius: surface.radius
        color: Qt.rgba(0, 0, 0, Quiet.light ? 0.22 : 0.5)
        blur: 28
        spread: 0
        offset.y: 10
    }

    Rectangle {
        id: surface

        anchors.fill: parent
        radius: 8
        color: Qt.alpha(Quiet.panel, 0.94)
        border.width: 1
        border.color: Quiet.light ? Qt.rgba(0, 0, 0, 0.14) : Qt.rgba(0, 0, 0, 0.6)

        Rectangle {
            anchors.fill: parent
            anchors.margins: 1
            radius: parent.radius - 1
            color: "transparent"
            border.width: 1
            border.color: Quiet.light ? Qt.rgba(1, 1, 1, 0.6) : Qt.rgba(1, 1, 1, 0.12)
        }
    }

    Column {
        id: menuColumn

        x: 5
        y: 5
        width: root.width - 10

        Repeater {
            model: root.items

            delegate: Item {
                id: row

                required property var modelData

                width: menuColumn.width
                height: modelData.separator ? 11 : 22

                Rectangle {
                    visible: row.modelData.separator === true
                    anchors.verticalCenter: parent.verticalCenter
                    x: 9
                    width: parent.width - 18
                    height: 1
                    color: Quiet.light ? Qt.rgba(0, 0, 0, 0.1) : Qt.rgba(1, 1, 1, 0.12)
                }

                Rectangle {
                    visible: !row.modelData.separator
                    anchors.fill: parent
                    radius: 4
                    color: hover.containsMouse ? Quiet.accent : "transparent"

                    Text {
                        x: 8
                        anchors.verticalCenter: parent.verticalCenter
                        visible: row.modelData.checked === true
                        text: "✓"
                        color: hover.containsMouse ? "white" : Quiet.ink
                        font.pixelSize: 13
                        font.weight: Font.DemiBold
                    }

                    Text {
                        x: 24
                        width: parent.width - 36
                        anchors.verticalCenter: parent.verticalCenter
                        text: row.modelData.label ?? ""
                        color: hover.containsMouse ? "white" : Quiet.ink
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: hover

                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: root.triggered(row.modelData.action)
                    }
                }
            }
        }
    }
}
