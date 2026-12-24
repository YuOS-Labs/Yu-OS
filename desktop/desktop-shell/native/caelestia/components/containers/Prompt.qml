import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import qs.components
import qs.services

// A question the system asks in the middle of the screen in use.
Sheet {
    id: root

    property int cardWidth: 300
    property url picture
    // A line drawing in the corner of the picture.
    property string badge
    property color badgeColor: Quiet.accent
    property string title
    property string message
    default property alias extras: extra.data

    panelWidth: Math.min(Math.round(cardWidth * Math.max(1, GlobalConfig.appearance.font.scale)), width - 48)
    panelHeight: Math.min(body.implicitHeight + 40, height - 96)
    onShownChanged: {
        if (shown)
            screen = Screens.screens.find(s => Hypr.monitorFor(s)?.focused)
                ?? Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    ColumnLayout {
        id: body

        x: 20
        y: 20
        width: parent.width - 40
        height: Math.min(implicitHeight, root.height - 136)
        spacing: 0

        Item {
            Layout.alignment: Qt.AlignHCenter
            Layout.bottomMargin: 12
            visible: `${root.picture}` !== ""
            implicitWidth: 56
            implicitHeight: 56

            Image {
                anchors.fill: parent
                anchors.margins: 2
                source: root.picture
                sourceSize: Qt.size(128, 128)
                fillMode: Image.PreserveAspectFit
            }

            Rectangle {
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                visible: root.badge !== ""
                width: 22
                height: 22
                radius: 11
                color: root.badgeColor
                border.width: 1.5
                border.color: Quiet.light ? "#ffffff" : "#24262d"

                ControlIcon {
                    anchors.centerIn: parent
                    size: 12
                    weight: 2
                    color: "#ffffff"
                    drawing: root.badge
                }
            }
        }

        Text {
            Layout.fillWidth: true
            text: root.title
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(15 * GlobalConfig.appearance.font.scale)
            font.weight: Font.DemiBold
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
        }

        Text {
            Layout.fillWidth: true
            Layout.topMargin: 6
            visible: text !== ""
            text: root.message
            textFormat: Text.PlainText
            color: Quiet.dim
            font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
            lineHeight: 1.2
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
        }

        ColumnLayout {
            id: extra

            Layout.fillWidth: true
            Layout.topMargin: 16
            spacing: 10
        }
    }
}
