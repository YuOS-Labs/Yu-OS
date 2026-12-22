import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import qs.services

ColumnLayout {
    id: root

    property string appName
    property string summary
    property string body
    default property alias headerButtons: header.data

    spacing: 4

    RowLayout {
        id: header

        Layout.fillWidth: true
        spacing: 4

        Text {
            Layout.fillWidth: true
            text: root.appName || Tr.tr("Notification")
            color: Quiet.dim
            font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }
    Text {
        Layout.fillWidth: true
        visible: text.length > 0
        text: root.summary
        color: Quiet.ink
        font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
        font.weight: Font.DemiBold
        elide: Text.ElideRight
        textFormat: Text.PlainText
    }
    Text {
        Layout.fillWidth: true
        visible: text.length > 0
        text: root.body
        color: Quiet.dim
        font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
        wrapMode: Text.WordWrap
        maximumLineCount: 3
        elide: Text.ElideRight
        textFormat: Text.PlainText
    }
}
