pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.I18n
import qs.services

// Up to four clocks on one card, each with its own style and colour.
Face {
    id: root

    property string highlighted: ""

    readonly property bool local: entry?.kind === "clock"
    readonly property var clocks: WorldClock.clocksOf(entry)
    readonly property var ground: WorldClock.backgroundOf(entry?.background ?? "auto")
    readonly property color groundInk: ground ? WorldClock.inkOn(WorldClock.mix(ground.from, ground.to, 0.5)) : ink
    readonly property bool bleeds: clocks.length === 1 && clocks[0].style === "sky"
    readonly property bool tiled: clocks.every(clock => clock.style === "sky")
    readonly property real inset: bleeds ? 0 : tiled ? 10 : 14
    readonly property int columns: size === "medium" ? clocks.length
        : clocks.length === 4 || size === "small" && clocks.length > 2 ? 2 : 1
    readonly property int rows: Math.ceil(clocks.length / columns)
    readonly property real gap: tiled ? 6 : size === "medium" && columns === 2 ? 24 : 8

    Rectangle {
        visible: root.ground !== null
        anchors.fill: parent
        radius: root.radius
        antialiasing: true
        gradient: Gradient {
            GradientStop {
                position: 0
                color: root.ground?.from ?? "transparent"
            }
            GradientStop {
                position: 1
                color: root.ground?.to ?? "transparent"
            }
        }
    }

    Repeater {
        model: root.clocks.length

        ClockFace {
            id: clock

            required property int index
            readonly property var chosen: root.clocks[index] ?? root.clocks[0]

            x: root.inset + index % root.columns * (width + root.gap)
            y: root.inset + Math.floor(index / root.columns) * (height + root.gap)
            width: (root.width - root.inset * 2 - root.gap * (root.columns - 1)) / root.columns
            height: (root.height - root.inset * 2 - root.gap * (root.rows - 1)) / root.rows
            corner: root.bleeds ? root.radius : 16
            style: chosen.style
            accent: chosen.color === "auto" ? root.groundInk : chosen.color
            ink: root.groundInk
            dim: root.ground ? Qt.alpha(root.groundInk, 0.72) : root.dim
            moment: WorldClock.at(chosen.city, WorldClock.minute)
            second: style === "classic" ? Time.seconds : -1
            besideDial: root.clocks.some(other => ["classic", "bold", "track", "ring"].includes(other.style))
            labelled: !(root.local && !root.wide && analog)
            name: root.local ? Time.format(Tr.trCtx("dddd", "date format")) : WorldClock.cityName(chosen.city)
            note: root.local ? Time.format(Tr.trCtx("MMMM d", "date format"))
                : width < (across ? 220 : 100) && moment.ahead ? WorldClock.aheadText(moment)
                : [WorldClock.dayText(moment), WorldClock.aheadText(moment)].filter(Boolean).join(" ")

            Rectangle {
                visible: root.highlighted === clock.chosen.city
                anchors.fill: parent
                anchors.margins: root.bleeds ? 3 : -5
                radius: root.bleeds ? root.radius - 3 : 18
                color: "transparent"
                border.width: 2
                border.color: root.ground || root.bleeds ? root.groundInk : Quiet.accent
            }
        }
    }
}
