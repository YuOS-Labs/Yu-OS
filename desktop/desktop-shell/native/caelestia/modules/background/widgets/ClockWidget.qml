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
    readonly property bool written: clocks.every(clock => ["digital", "flip", "dots"].includes(clock.style))
    readonly property real inset: bleeds ? 0 : tiled ? 8 : pad
    // Written times read best as a list; pictures stand side by side.
    readonly property int columns: clocks.length === 4 ? (size === "medium" && tiled ? 4 : size === "small" && written ? 1 : 2)
        : size === "medium" && !written ? clocks.length : 1
    readonly property int rows: Math.ceil(clocks.length / columns)
    readonly property real gap: tiled ? 6 : written && columns * rows > 1 ? Math.max(10, height * 0.045) : 8
    readonly property real across: columns === 2 && written ? 22 : tiled ? 6 : 8

    function clockAt(x: real, y: real): int {
        const column = Math.max(0, Math.min(columns - 1, Math.floor(x / width * columns)));
        const row = Math.max(0, Math.min(rows - 1, Math.floor(y / height * rows)));
        return Math.min(clocks.length - 1, row * columns + column);
    }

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

            x: root.inset + index % root.columns * (width + root.across)
            y: root.inset + Math.floor(index / root.columns) * (height + root.gap)
            width: (root.width - root.inset * 2 - root.across * (root.columns - 1)) / root.columns
            height: (root.height - root.inset * 2 - root.gap * (root.rows - 1)) / root.rows
            corner: root.bleeds ? root.radius : 16
            style: chosen.style
            accent: chosen.color === "auto" ? root.groundInk : chosen.color
            ink: root.groundInk
            dim: root.ground ? Qt.alpha(root.groundInk, 0.72) : root.dim
            moment: WorldClock.at(chosen.city, WorldClock.minute)
            second: style === "classic" ? Time.seconds : -1
            labelled: !(root.local && !root.wide && analog)
            name: root.local ? Time.format(Tr.trCtx("dddd", "date format")) : WorldClock.cityName(chosen.city)
            note: root.local ? Time.format(Tr.trCtx("MMMM d", "date format"))
                : width < 260 && moment.ahead ? WorldClock.aheadText(moment)
                : [WorldClock.dayText(moment), WorldClock.aheadText(moment)].filter(Boolean).join(" ")

            Rectangle {
                visible: root.highlighted === clock.chosen.city
                anchors.fill: parent
                anchors.margins: root.bleeds ? 3 : -4
                radius: root.bleeds ? root.radius - 3 : 16
                color: "transparent"
                border.width: 2
                border.color: root.ground || root.bleeds ? root.groundInk : Quiet.accent
            }
        }
    }
}
