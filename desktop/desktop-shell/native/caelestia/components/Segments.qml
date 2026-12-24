pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import qs.services

// One of a few choices side by side; the mark slides to the one that is picked.
Rectangle {
    id: root

    // {value, label}, and strong for a choice that gives something away.
    required property var options
    required property var picked
    readonly property bool strong: options.find(o => o.value === picked)?.strong ?? false

    signal chosen(value: var)

    Layout.fillWidth: true
    implicitHeight: 32
    radius: 10
    color: Quiet.field

    Glide {
        id: mark

        radius: root.radius - 3
        color: root.strong ? Quiet.accent : Quiet.light ? "#ffffff" : "#42ffffff"
        border.width: Quiet.light && !root.strong ? 1 : 0
        border.color: Quiet.line

        Behavior on color {
            ColorAnimation {
                duration: Motion.ms(140)
            }
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.margins: 3
        spacing: 2

        Repeater {
            model: root.options

            MouseArea {
                id: option

                required property var modelData
                readonly property bool on: root.picked === modelData.value

                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: label.implicitWidth + 16
                hoverEnabled: true
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.label
                Accessible.checked: on
                onOnChanged: {
                    if (on)
                        mark.row = option;
                }
                Component.onCompleted: {
                    if (on)
                        mark.row = option;
                }
                onClicked: root.chosen(modelData.value)

                Text {
                    id: label

                    anchors.fill: parent
                    anchors.leftMargin: 4
                    anchors.rightMargin: 4
                    text: option.modelData.label
                    textFormat: Text.PlainText
                    color: option.on && root.strong ? "#ffffff" : Quiet.ink
                    opacity: option.on || option.containsMouse ? 1 : 0.72
                    font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                    font.weight: Font.Medium
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }
            }
        }
    }
}
