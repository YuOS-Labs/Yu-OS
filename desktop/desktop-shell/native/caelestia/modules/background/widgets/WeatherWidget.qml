pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.I18n
import qs.services

Face {
    id: root

    readonly property bool known: Boolean(Weather.cc)
    readonly property bool night: known && !Weather.cc.isDay
    readonly property string category: known ? WidgetHub.weatherCategory() : "cloud"
    readonly property var today: Weather.forecast?.[0] ?? null
    readonly property var tones: ({
        sun: night ? ["#0e1740", "#3a4a8c"] : ["#2f7fe6", "#74b9f8"],
        cloud: night ? ["#1a2338", "#455270"] : ["#55799f", "#8fabc6"],
        rain: night ? ["#172133", "#3b4d68"] : ["#3f5876", "#7391b0"],
        snow: night ? ["#26365a", "#6a83ad"] : ["#6388b8", "#a2bddb"],
        storm: ["#262b49", "#5d6292"]
    })[category]

    Rectangle {
        anchors.fill: parent
        radius: root.radius
        antialiasing: true
        gradient: Gradient {
            GradientStop {
                position: 0
                color: root.tones[0]
            }
            GradientStop {
                position: 1
                color: root.tones[1]
            }
        }
    }

    Item {
        width: 172
        height: parent.height

        Text {
            x: root.pad
            y: 10
            width: 100
            text: Weather.city || Quiet.dockWeatherLocation || Tr.tr("Weather")
            color: "#ffffff"
            font.pixelSize: 14
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        WeatherGlyph {
            anchors.right: parent.right
            anchors.rightMargin: root.wide ? 12 : 10
            y: 8
            width: 52
            height: 52
            category: root.category
            night: root.night
        }

        Text {
            x: root.pad - 3
            y: 40
            text: WidgetHub.currentTempText()
            color: "#ffffff"
            font.family: root.numerals
            font.pixelSize: 62
            font.weight: Font.Medium
            textFormat: Text.PlainText
        }

        Column {
            x: root.pad
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 9
            spacing: 1

            Text {
                width: 148
                text: Weather.description
                color: "#ffffff"
                font.pixelSize: 13
                font.weight: Font.Medium
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }

            Text {
                visible: root.today !== null
                text: root.today ? `↑${WidgetHub.formatTempValue(root.today.maxTempC)}  ↓${WidgetHub.formatTempValue(root.today.minTempC)}` : ""
                color: Qt.rgba(1, 1, 1, 0.82)
                font.pixelSize: 12
                textFormat: Text.PlainText
            }
        }
    }

    Row {
        visible: root.wide
        anchors.right: parent.right
        anchors.rightMargin: root.pad - 4
        y: 11

        Repeater {
            model: root.wide ? (Weather.forecast ?? []).slice(1, 6) : []

            Column {
                id: day

                required property var modelData

                width: 37
                spacing: 20

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: Tr.formatDateTime(new Date(day.modelData.date), "ddd")
                    color: Qt.rgba(1, 1, 1, 0.82)
                    font.pixelSize: 13
                    textFormat: Text.PlainText
                }

                WeatherGlyph {
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 35
                    height: 35
                    category: WidgetHub.weatherCategory(day.modelData.weatherCode)
                }

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: WidgetHub.formatTempValue(day.modelData.maxTempC)
                    color: "#ffffff"
                    font.pixelSize: 15
                    font.weight: Font.DemiBold
                    textFormat: Text.PlainText
                }

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: WidgetHub.formatTempValue(day.modelData.minTempC)
                    color: Qt.rgba(1, 1, 1, 0.7)
                    font.pixelSize: 13
                    textFormat: Text.PlainText
                }
            }
        }
    }
}
