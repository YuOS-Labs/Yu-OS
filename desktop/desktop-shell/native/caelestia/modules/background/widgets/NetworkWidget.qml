pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.Services
import qs.services

// Download grows up from the middle line, upload grows down.
Face {
    id: root

    readonly property color downColor: Quiet.light ? "#2e90fa" : "#53b1fd"
    readonly property color upColor: Quiet.light ? "#8b5cf6" : "#a78bfa"
    readonly property real peak: Math.max(32768, ...WidgetHub.rxHistory, ...WidgetHub.txHistory)

    Column {
        x: root.pad
        y: root.pad
        spacing: root.wide ? 0 : 5

        Repeater {
            model: [
                { icon: "arrow_downward", color: root.downColor },
                { icon: "arrow_upward", color: root.upColor }
            ]

            Row {
                id: rate

                required property var modelData
                required property int index
                readonly property string amount: WidgetHub.formatRate(index ? NetworkUsage.uploadSpeed : NetworkUsage.downloadSpeed)

                height: root.wide ? (root.height - root.pad * 2) / 2 : implicitHeight
                spacing: root.wide ? 9 : 7

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: root.wide ? 38 : 27
                    height: width
                    radius: width / 2
                    color: Qt.alpha(rate.modelData.color, 0.16)

                    Symbol {
                        anchors.centerIn: parent
                        text: rate.modelData.icon
                        size: root.wide ? 24 : 18
                        color: rate.modelData.color
                    }
                }

                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: `${rate.amount}<font size="1" color="${root.dim}"> /s</font>`
                    textFormat: Text.StyledText
                    color: root.ink
                    font.family: root.numerals
                    font.pixelSize: root.wide ? 30 : 23
                    font.weight: Font.DemiBold
                }
            }
        }
    }

    Row {
        id: chart

        readonly property real pitch: width / WidgetHub.rxHistory.length

        x: root.wide ? 164 : root.pad
        y: root.wide ? root.pad : 78
        width: root.width - x - root.pad
        height: root.height - y - root.pad

        Repeater {
            model: WidgetHub.rxHistory.length

            Item {
                id: bar

                required property int index

                function reach(bytes: real): real {
                    return Math.max(2.5, Math.pow(bytes / root.peak, 0.6) * (chart.height / 2 - 2));
                }

                width: chart.pitch
                height: chart.height

                Rectangle {
                    anchors.bottom: parent.verticalCenter
                    anchors.bottomMargin: 1
                    width: parent.width * 0.58
                    height: bar.reach(WidgetHub.rxHistory[bar.index])
                    radius: Math.min(width, height) / 2
                    antialiasing: true
                    color: root.downColor
                }

                Rectangle {
                    anchors.top: parent.verticalCenter
                    anchors.topMargin: 1
                    width: parent.width * 0.58
                    height: bar.reach(WidgetHub.txHistory[bar.index])
                    radius: Math.min(width, height) / 2
                    antialiasing: true
                    color: root.upColor
                }
            }
        }
    }
}
