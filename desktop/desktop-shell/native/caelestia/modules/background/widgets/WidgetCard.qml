pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import qs.services

// A widget as it appears on the desktop, in the gallery and in the clock editor.
Item {
    id: root

    property string wkey
    property string size: "small"
    property var entry: null
    property var snapshot: null
    property string error: ""
    property string highlighted: ""
    property bool lifted: false
    property bool outlined: false

    readonly property var info: WidgetHub.itemByKey(wkey)

    readonly property real radius: 24

    signal opened(string uri)
    signal invoked(var action)

    // Which clock of a clock widget is at this point.
    function clockAt(x: real, y: real): int {
        return loader.item?.clockAt?.(x, y) ?? -1;
    }

    implicitWidth: WidgetHub.cardSize(size).width
    implicitHeight: WidgetHub.cardSize(size).height

    RectangularShadow {
        anchors.fill: surface
        radius: root.radius
        blur: root.lifted ? 34 : 22
        spread: -4
        offset.y: root.lifted ? 12 : 6
        color: Quiet.light ? Qt.alpha("#151517", root.lifted ? 0.26 : 0.16) : Qt.rgba(0, 0, 0, root.lifted ? 0.55 : 0.4)
    }

    Rectangle {
        id: surface

        anchors.fill: parent
        radius: root.radius
        antialiasing: true
        gradient: Gradient {
            GradientStop {
                position: 0
                color: Quiet.light ? "#ffffff" : "#2b2b2d"
            }
            GradientStop {
                position: 1
                color: Quiet.light ? "#f6f6f7" : "#1a1a1c"
            }
        }
    }

    Component {
        id: appFace

        AppWidget {
            snapshot: root.snapshot
            error: root.error
            onOpened: uri => root.opened(uri)
            onInvoked: action => root.invoked(action)
        }
    }

    Component {
        id: clockFace

        ClockWidget {
            highlighted: root.highlighted
        }
    }

    Component {
        id: weatherFace

        WeatherWidget {}
    }

    Component {
        id: systemFace

        SystemWidget {}
    }

    Component {
        id: networkFace

        NetworkWidget {}
    }

    Component {
        id: progressFace

        ProgressWidget {}
    }

    Component {
        id: mediaFace

        MediaWidget {}
    }

    Component {
        id: focusFace

        FocusWidget {}
    }

    Component {
        id: actionsFace

        ActionsWidget {}
    }

    Loader {
        id: loader

        anchors.fill: parent
        sourceComponent: ({
            clock: clockFace,
            world_clock: clockFace,
            weather: weatherFace,
            cpu_sparkline: systemFace,
            net_sparkline: networkFace,
            dot_progress: progressFace,
            now_playing: mediaFace,
            pomodoro: focusFace,
            quick_actions: actionsFace
        })[root.wkey] ?? appFace
    }

    Binding {
        target: loader.item
        property: "size"
        value: root.size
    }

    Binding {
        target: loader.item
        property: "radius"
        value: root.radius
    }

    Binding {
        target: loader.item
        property: "info"
        value: root.info
    }

    Binding {
        target: loader.item
        property: "entry"
        value: root.entry ?? { kind: root.wkey }
    }

    Rectangle {
        anchors.fill: parent
        radius: root.radius
        antialiasing: true
        color: "transparent"
        border.width: root.outlined ? 2 : 1
        border.color: root.outlined ? Quiet.accent : Quiet.light ? Qt.rgba(0, 0, 0, 0.07) : Qt.rgba(1, 1, 1, 0.12)
    }
}
