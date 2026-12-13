import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Effects
import Caelestia.Config
import qs.services

// macOS-style context menu shared by the file picker's item and folder menus.
Menu {
    id: menu

    property bool hasChecks: false
    readonly property real fontScale: GlobalConfig.appearance.font.scale

    popupType: Popup.Item
    padding: 5

    delegate: MenuItem {
        id: item

        readonly property color labelColor: highlighted && enabled ? "#ffffff" : (Quiet.light ? "#151c28" : "#eef2f8")

        implicitWidth: 226
        implicitHeight: 24
        leftPadding: menu.hasChecks ? 22 : 10
        rightPadding: 22
        topPadding: 0
        bottomPadding: 0

        indicator: Text {
            x: 8
            anchors.verticalCenter: parent.verticalCenter
            visible: item.checked
            text: "✓"
            color: item.labelColor
            font.pixelSize: Math.round(12 * menu.fontScale)
        }

        arrow: Text {
            x: item.width - width - 9
            anchors.verticalCenter: parent.verticalCenter
            visible: item.subMenu !== null
            text: "›"
            color: item.labelColor
            font.pixelSize: Math.round(15 * menu.fontScale)
        }

        contentItem: Text {
            text: item.text
            color: item.labelColor
            opacity: item.enabled ? 1 : 0.4
            font.pixelSize: Math.round(13 * menu.fontScale)
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        background: Rectangle {
            radius: 5
            color: item.highlighted && item.enabled ? "#005cfe" : "transparent"
        }
    }

    background: Item {
        implicitWidth: 236

        RectangularShadow {
            anchors.fill: parent
            radius: 10
            blur: 14
            offset.y: 4
            color: Qt.rgba(0, 0, 0, Quiet.light ? 0.18 : 0.34)
        }

        Rectangle {
            anchors.fill: parent
            radius: 10
            color: Quiet.light ? "#fcfdff" : "#141925"
            border.width: 1
            border.color: Quiet.light ? Qt.alpha("#0f2042", 0.14) : Qt.rgba(1, 1, 1, 0.14)
        }
    }
}
