pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes

// A coloured weather picture for the given WidgetHub.weatherCategory().
Item {
    id: root

    property string category: "sun"
    property bool night: false

    readonly property bool clear: category === "sun"

    Item {
        width: 48
        height: 48
        scale: root.width / 48
        transformOrigin: Item.TopLeft

        Rectangle {
            visible: root.clear && !root.night
            anchors.centerIn: parent
            width: 42
            height: 42
            radius: 21
            antialiasing: true
            color: "#33ffd84d"
        }

        Rectangle {
            visible: !root.night && ["sun", "cloud"].includes(root.category)
            x: root.clear ? 10 : 22
            y: root.clear ? 10 : 5
            width: root.clear ? 28 : 20
            height: width
            radius: width / 2
            antialiasing: true
            gradient: Gradient {
                GradientStop {
                    position: 0
                    color: "#ffe26a"
                }
                GradientStop {
                    position: 1
                    color: "#ffb52e"
                }
            }
        }

        Shape {
            visible: root.night && ["sun", "cloud"].includes(root.category)
            x: root.clear ? 6 : 20
            y: root.clear ? 6 : 1
            scale: root.clear ? 1 : 0.62
            transformOrigin: Item.TopLeft
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                fillColor: "#fff1c2"
                strokeColor: "transparent"

                PathSvg {
                    path: "M22 3 A15.5 15.5 0 1 0 34 24 A13 13 0 0 1 22 3 Z"
                }
            }
        }

        Shape {
            visible: !root.clear
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                strokeColor: "transparent"
                fillGradient: LinearGradient {
                    y1: 10
                    y2: 36

                    GradientStop {
                        position: 0
                        color: "#ffffff"
                    }
                    GradientStop {
                        position: 1
                        color: "#d5e2f2"
                    }
                }

                PathSvg {
                    path: root.category === "cloud"
                        ? "M12.5 39 H35 A8.6 8.6 0 0 0 36 21.8 A12.2 12.2 0 0 0 12.9 20.6 A9.2 9.2 0 0 0 12.5 39 Z"
                        : "M12.5 32 H35 A8.6 8.6 0 0 0 36 14.8 A12.2 12.2 0 0 0 12.9 13.6 A9.2 9.2 0 0 0 12.5 32 Z"
                }
            }
        }

        Repeater {
            model: root.category === "rain" ? [14, 23, 32] : []

            Rectangle {
                required property int modelData
                required property int index

                x: modelData
                y: index === 1 ? 37 : 35
                width: 3
                height: 9
                radius: 1.5
                rotation: 18
                antialiasing: true
                color: "#8fd0ff"
            }
        }

        Repeater {
            model: root.category === "snow" ? [[12, 36], [22, 40], [32, 36]] : []

            Rectangle {
                required property var modelData

                x: modelData[0]
                y: modelData[1]
                width: 5
                height: 5
                radius: 2.5
                antialiasing: true
                color: "#ffffff"
            }
        }

        Shape {
            visible: root.category === "storm"
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                fillColor: "#ffd23f"
                strokeColor: "transparent"

                PathSvg {
                    path: "M25 27 L17 38 H23 L20.5 47 L31 35 H24.5 L28.5 27 Z"
                }
            }
        }
    }
}
