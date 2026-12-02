import QtQuick
import QtQuick.Layouts
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.effects
import qs.services

StyledRect {
    id: root

    required property Toast modelData

    readonly property color accentColour: {
        if (root.modelData.type === Toast.Success)
            return Colours.palette.m3success;
        if (root.modelData.type === Toast.Warning)
            return Colours.palette.m3secondary;
        if (root.modelData.type === Toast.Error)
            return Colours.palette.m3error;
        return Colours.palette.m3primary;
    }

    implicitWidth: Math.min(layout.implicitWidth + Tokens.padding.large * 2, Tokens.sizes.utilities.toastWidth - Tokens.padding.medium * 2)
    implicitHeight: layout.implicitHeight + Tokens.padding.medium * 2

    radius: Tokens.rounding.medium
    color: Colours.palette.m3surfaceContainerHigh

    Elevation {
        anchors.fill: parent
        radius: parent.radius
        opacity: parent.opacity
        z: -1
        level: 3
    }

    RowLayout {
        id: layout

        anchors.fill: parent
        anchors.topMargin: Tokens.padding.medium
        anchors.bottomMargin: Tokens.padding.medium
        anchors.leftMargin: Tokens.padding.large
        anchors.rightMargin: Tokens.padding.large
        spacing: Tokens.spacing.medium

        MaterialIcon {
            id: icon

            text: root.modelData.icon
            color: root.accentColour
            fontStyle: Tokens.font.icon.builders.large.build()
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.minimumWidth: 0

            StyledText {
                id: title

                Layout.fillWidth: true
                text: Tr.trMarked(root.modelData.title)
                color: Colours.palette.m3onSurface
                font: Tokens.font.title.small
                elide: Text.ElideRight
            }
        }

        Item {
            visible: root.modelData.type === Toast.Error
            Layout.preferredWidth: 20
            Layout.preferredHeight: 20

            StateLayer {
                radius: Tokens.rounding.full
                color: root.accentColour
                onClicked: Notifs.reportIssue(root.modelData.title, root.modelData.message || root.modelData.title)
            }

            MaterialIcon {
                anchors.centerIn: parent
                text: "error_outline"
                color: root.accentColour
                fontStyle: Tokens.font.icon.small
            }
        }
    }

    Rectangle {
        width: 3
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.topMargin: Tokens.padding.small
        anchors.bottomMargin: Tokens.padding.small
        color: root.accentColour
        radius: width
    }
}
