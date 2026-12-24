pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import Caelestia.Services
import qs.services

Face {
    id: root

    readonly property color cpuColor: Quiet.light ? "#12b76a" : "#34d399"
    readonly property color memoryColor: Quiet.light ? "#2e90fa" : "#53b1fd"
    readonly property var gauges: [
        {
            label: "CPU",
            value: Cpu.percentage,
            color: cpuColor,
            history: WidgetHub.cpuHistory,
            detail: Cpu.temperature > 0 ? `${Math.round(Cpu.temperature)}°C` : ""
        },
        {
            label: "RAM",
            value: Memory.percentage,
            color: memoryColor,
            history: WidgetHub.memHistory,
            detail: `${(Memory.used / 1048576).toFixed(1)} / ${Math.round(Memory.total / 1048576)} GiB`
        }
    ]

    Item {
        width: 172
        height: parent.height

        Ring {
            id: outer

            anchors.horizontalCenter: parent.horizontalCenter
            y: root.wide ? 20 : 14
            width: root.wide ? 132 : 112
            height: width
            thickness: 13
            value: Cpu.percentage
            color: root.cpuColor
        }

        Ring {
            anchors.centerIn: outer
            width: outer.width - 32
            height: width
            thickness: 13
            value: Memory.percentage
            color: root.memoryColor
        }

        Row {
            visible: !root.wide
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 13
            spacing: 14

            Repeater {
                model: 2

                Row {
                    id: legend

                    required property int index
                    readonly property var gauge: root.gauges[index]

                    spacing: 4

                    Text {
                        text: legend.gauge.label
                        color: root.dim
                        font.pixelSize: 12
                    }

                    Text {
                        text: `${Math.round(legend.gauge.value * 100)}%`
                        color: legend.gauge.color
                        font.pixelSize: 12
                        font.weight: Font.Bold
                    }
                }
            }
        }
    }

    Column {
        visible: root.wide
        x: 176
        anchors.verticalCenter: parent.verticalCenter
        spacing: 12

        Repeater {
            model: root.wide ? 2 : 0

            Item {
                id: row

                required property int index
                readonly property var gauge: root.gauges[index]

                width: root.width - 176 - 18
                height: 62

                Text {
                    text: `${Math.round(row.gauge.value * 100)}%`
                    color: root.ink
                    font.family: root.numerals
                    font.pixelSize: 24
                    font.weight: Font.DemiBold
                }

                Text {
                    anchors.right: parent.right
                    y: 9
                    text: [row.gauge.label, row.gauge.detail].filter(Boolean).join("  ")
                    color: root.dim
                    font.pixelSize: 11
                }

                Shape {
                    id: spark

                    readonly property var points: row.gauge.history.map((sample, index, all) =>
                        Qt.point(index * width / (all.length - 1), height - 1.5 - sample * (height - 3)))

                    y: 34
                    width: parent.width
                    height: 28
                    preferredRendererType: Shape.CurveRenderer

                    ShapePath {
                        strokeColor: "transparent"
                        fillGradient: LinearGradient {
                            y2: spark.height

                            GradientStop {
                                position: 0
                                color: Qt.alpha(row.gauge.color, 0.32)
                            }
                            GradientStop {
                                position: 1
                                color: Qt.alpha(row.gauge.color, 0)
                            }
                        }

                        PathPolyline {
                            path: [Qt.point(0, spark.height), ...spark.points, Qt.point(spark.width, spark.height)]
                        }
                    }

                    ShapePath {
                        fillColor: "transparent"
                        strokeColor: row.gauge.color
                        strokeWidth: 2
                        capStyle: ShapePath.RoundCap
                        joinStyle: ShapePath.RoundJoin

                        PathPolyline {
                            path: spark.points
                        }
                    }
                }
            }
        }
    }
}
