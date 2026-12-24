import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.I18n
import qs.services

// What a notification says, beside the picture of who says it.
RowLayout {
    id: root

    property string appName
    property url icon
    // A person or a thumbnail; the App then shrinks into its corner.
    property string picture
    property string summary
    property string body
    property string time
    default property alias tools: tools.data

    spacing: 11

    Item {
        Layout.alignment: Qt.AlignTop
        implicitWidth: 36
        implicitHeight: 36

        Image {
            visible: !face.visible
            anchors.fill: parent
            source: root.icon.toString() !== "" ? root.icon : Quickshell.iconPath("yuos", "application-x-executable")
            sourceSize: Qt.size(72, 72)
            fillMode: Image.PreserveAspectFit
            asynchronous: true
        }

        ClippingRectangle {
            id: face

            visible: root.picture !== "" && portrait.status !== Image.Error
            anchors.fill: parent
            radius: 11
            color: Quiet.field

            Image {
                id: portrait

                anchors.fill: parent
                source: root.picture
                sourceSize: Qt.size(96, 96)
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
            }
        }

        Image {
            visible: face.visible && root.icon.toString() !== ""
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: -4
            width: 17
            height: 17
            source: root.icon
            sourceSize: Qt.size(34, 34)
            fillMode: Image.PreserveAspectFit
            asynchronous: true
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        Layout.alignment: root.body === "" ? Qt.AlignVCenter : Qt.AlignTop
        spacing: 2

        RowLayout {
            Layout.fillWidth: true
            spacing: 6

            Text {
                Layout.fillWidth: true
                text: root.summary || root.appName || Tr.tr("Notification")
                color: Quiet.ink
                font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                font.weight: Font.DemiBold
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }

            Text {
                visible: text !== ""
                text: root.time
                color: Quiet.dim
                font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
            }

            RowLayout {
                id: tools

                spacing: 2
            }
        }

        Text {
            Layout.fillWidth: true
            visible: text !== ""
            text: root.body
            color: Quiet.dim
            font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
            lineHeight: 1.08
            wrapMode: Text.WordWrap
            maximumLineCount: 3
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }
}
