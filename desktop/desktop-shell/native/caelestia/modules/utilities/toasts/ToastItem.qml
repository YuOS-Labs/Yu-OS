import QtQuick
import QtQuick.Effects
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.services

Rectangle {
    id: root

    required property Toast modelData

    readonly property color accentColour: {
        if (root.modelData.type === Toast.Success)
            return "#1DB954";
        if (root.modelData.type === Toast.Warning)
            return "#F5A524";
        if (root.modelData.type === Toast.Error)
            return "#F04438";
        return Quiet.accent;
    }

    readonly property int leftContentMargin: 16
    readonly property int rightContentMargin: 12
    readonly property int maxWidth: 320
    readonly property int maxTitleWidth: maxWidth - leftContentMargin - rightContentMargin - iconBox.width - contentRow.spacing - (reportBtn.visible ? reportBtn.width + contentRow.spacing : 0)

    implicitWidth: Math.min(maxWidth, leftContentMargin + Math.ceil(contentRow.implicitWidth) + rightContentMargin)
    implicitHeight: 34

    radius: 8
    color: Quiet.light ? "#ffffff" : "#16181e"
    border.width: 1
    border.color: Quiet.light ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.09)

    RectangularShadow {
        anchors.fill: parent
        radius: parent.radius
        blur: 16
        spread: -2
        offset.y: 4
        color: Quiet.light ? Qt.rgba(0, 0, 0, 0.11) : Qt.rgba(0, 0, 0, 0.42)
        z: -1
    }

    Rectangle {
        x: 6
        width: 3
        height: 16
        anchors.verticalCenter: parent.verticalCenter
        color: root.accentColour
        radius: 1.5
    }

    Row {
        id: contentRow

        anchors.left: parent.left
        anchors.leftMargin: root.leftContentMargin
        anchors.verticalCenter: parent.verticalCenter
        spacing: 7

        Item {
            id: iconBox

            width: 16
            height: 16
            anchors.verticalCenter: parent.verticalCenter

            MaterialIcon {
                anchors.centerIn: parent
                text: root.modelData.icon
                color: root.accentColour
                grade: Quiet.light ? 0 : -25
                fontStyle: Tokens.font.icon.size(11).build()
            }
        }

        Text {
            id: title

            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(Math.ceil(implicitWidth), root.maxTitleWidth)
            text: Tr.trMarked(root.modelData.title)
            color: Quiet.ink
            font.family: Tokens.font.body.small.family
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: Font.Medium
            textFormat: Text.PlainText
            maximumLineCount: 1
            elide: Text.ElideRight
            renderType: Text.NativeRendering
        }

        Rectangle {
            id: reportBtn

            visible: root.modelData.type === Toast.Error
            width: 18
            height: 18
            radius: 9
            anchors.verticalCenter: parent.verticalCenter
            color: reportMouse.containsMouse ? Quiet.field : "transparent"

            MaterialIcon {
                anchors.centerIn: parent
                text: "error_outline"
                color: root.accentColour
                grade: Quiet.light ? 0 : -25
                fontStyle: Tokens.font.icon.size(10).build()
            }

            MouseArea {
                id: reportMouse

                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: mouse => {
                    mouse.accepted = true;
                    Notifs.reportIssue(root.modelData.title, root.modelData.message || root.modelData.title);
                    root.modelData.close();
                }
            }
        }
    }
}
