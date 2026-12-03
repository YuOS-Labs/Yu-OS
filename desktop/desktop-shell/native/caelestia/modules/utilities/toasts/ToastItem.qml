import QtQuick
import QtQuick.Layouts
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

    readonly property int maxWidth: 340
    readonly property int reportSlot: reportBtn.visible ? reportBtn.implicitWidth + 8 : 0

    implicitWidth: Math.min(maxWidth, Math.ceil(Math.max(titleMetrics.advanceWidth, titleMetrics.boundingRect.width)) + 2 + icon.implicitWidth + 10 + reportSlot + 16 + 14)
    implicitHeight: Math.max(40, Math.ceil(title.implicitHeight) + 20)

    radius: 10
    color: Quiet.panel
    border.width: 1
    border.color: Quiet.floatingLine

    Rectangle {
        width: 3
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.topMargin: 8
        anchors.bottomMargin: 8
        color: root.accentColour
        radius: 3
    }

    TextMetrics {
        id: titleMetrics

        font: title.font
        text: title.text
    }

    RowLayout {
        id: layout

        anchors.fill: parent
        anchors.topMargin: 10
        anchors.bottomMargin: 10
        anchors.leftMargin: 16
        anchors.rightMargin: 14
        spacing: 10

        MaterialIcon {
            id: icon

            text: root.modelData.icon
            color: root.accentColour
            grade: Quiet.light ? 0 : -25
            fontStyle: Tokens.font.icon.medium
        }

        Text {
            id: title

            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: Tr.trMarked(root.modelData.title)
            color: Quiet.ink
            font.pixelSize: 13
            font.weight: Font.DemiBold
            textFormat: Text.PlainText
            maximumLineCount: 1
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }

        Rectangle {
            id: reportBtn

            visible: root.modelData.type === Toast.Error
            implicitWidth: 22
            implicitHeight: 22
            radius: 11
            color: reportMouse.containsMouse ? Quiet.field : "transparent"

            MaterialIcon {
                anchors.centerIn: parent
                text: "error_outline"
                color: root.accentColour
                grade: Quiet.light ? 0 : -25
                fontStyle: Tokens.font.icon.small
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
