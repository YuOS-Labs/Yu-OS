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
            x: 16
            y: 14
            width: 92
            text: Weather.city || Quiet.dockWeatherLocation || Tr.tr("Weather")
            color: "#ffffff"
            font.pixelSize: 14
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        WeatherGlyph {
            anchors.right: parent.right
            anchors.rightMargin: 12
            y: 10
            width: 48
            height: 48
            category: root.category
            night: root.night
        }

        Text {
            x: 14
            y: 46
            text: WidgetHub.currentTempText()
            color: "#ffffff"
            font.family: root.numerals
            font.pixelSize: 54
            font.weight: Font.Medium
            textFormat: Text.PlainText
        }

        Column {
            x: 16
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 14
            spacing: 2

            Text {
                width: 140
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
        anchors.rightMargin: 14
        anchors.verticalCenter: parent.verticalCenter

        Repeater {
            model: root.wide ? (Weather.forecast ?? []).slice(1, 5) : []

            Column {
                id: day

                required property var modelData

                width: 42
                spacing: 7

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: Tr.formatDateTime(new Date(day.modelData.date), "ddd")
                    color: Qt.rgba(1, 1, 1, 0.82)
                    font.pixelSize: 12
                    textFormat: Text.PlainText
                }

                WeatherGlyph {
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 30
                    height: 30
                    category: WidgetHub.weatherCategory(day.modelData.weatherCode)
                }

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: WidgetHub.formatTempValue(day.modelData.maxTempC)
                    color: "#ffffff"
                    font.pixelSize: 14
                    font.weight: Font.DemiBold
                    textFormat: Text.PlainText
                }

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: WidgetHub.formatTempValue(day.modelData.minTempC)
                    color: Qt.rgba(1, 1, 1, 0.7)
                    font.pixelSize: 12
                    textFormat: Text.PlainText
                }
            }
        }
    }
}
