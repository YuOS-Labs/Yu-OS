pragma ComponentBehavior: Bound

import QtQuick
import qs.services

// One clock in the chosen style, fitted to the item's size.
Item {
    id: root

    property string style: "classic"
    property color accent: "#ff9f0a"
    property color ink: Quiet.ink
    property color dim: Quiet.dim
    property var moment: WorldClock.at("local", WorldClock.minute)
    // -1 leaves out the second hand.
    property int second: -1
    property string name: ""
    property string note: ""
    property bool labelled: true
    property real corner: 16

    readonly property bool analog: ["classic", "bold", "track", "ring"].includes(style)
    readonly property bool written: !analog && style !== "sky"
    readonly property bool roomy: height >= 96
    readonly property string numerals: "Google Sans Flex"

    // A dial has its name beside or below it.
    readonly property bool across: labelled && width > height * 1.35
    readonly property real labelHeight: labelled && !across ? label.height + (roomy ? 6 : 3) : 0

    // A written time takes whichever place lets it grow the most: under its name,
    // beside it, or with the minutes below the hours in a tall space.
    readonly property real shape: ({ digital: 3.72, flip: 1.9, dots: 3.57 })[style] ?? 1
    readonly property bool piled: labelled && style !== "flip" && height > width * 0.75
    readonly property int nameSize: Math.max(12, Math.min(18, Math.round(Math.min(width * 0.09, height * 0.2))))
    readonly property real captionSpace: labelled ? Math.round(nameSize * 1.35) + Math.min(10, Math.max(3, height * 0.08)) : 0
    readonly property bool beside: labelled && !piled
        && Math.min(height * 0.8, width * 0.6 / shape) > Math.min(height - captionSpace, width / shape) * 1.25

    Component {
        id: classicDial

        Rectangle {
            id: dial

            readonly property color hands: root.moment.night ? "#f6f6f7" : "#1d1d1f"

            radius: width / 2
            color: root.moment.night ? "#202022" : "#ffffff"
            border.width: 1
            border.color: root.moment.night ? Qt.rgba(1, 1, 1, 0.14) : Qt.rgba(0, 0, 0, 0.1)
            antialiasing: true

            Ticks {
                model: dial.width < 92 ? 12 : 0
                length: dial.width * 0.07
                thickness: Math.max(1.4, dial.width * 0.022)
                inset: dial.width * 0.06
                color: Qt.alpha(dial.hands, 0.5)
            }

            Repeater {
                model: dial.width < 92 ? 0 : 12

                Text {
                    required property int index
                    readonly property real angle: (index + 1) * Math.PI / 6

                    x: dial.width / 2 + Math.sin(angle) * dial.width * 0.4 - width / 2
                    y: dial.height / 2 - Math.cos(angle) * dial.height * 0.4 - height / 2
                    text: index + 1
                    color: dial.hands
                    font.family: root.numerals
                    font.pixelSize: Math.round(dial.width * 0.115)
                    font.weight: Font.DemiBold
                }
            }

            Hand {
                width: Math.max(2.6, dial.width * 0.045)
                height: dial.width * 0.27
                color: dial.hands
                turn: root.moment.hour / 12
            }

            Hand {
                width: Math.max(2.2, dial.width * 0.036)
                height: dial.width * 0.4
                color: dial.hands
                turn: root.moment.minutes / 60
            }

            Hand {
                visible: root.second >= 0
                width: Math.max(1.2, dial.width * 0.013)
                height: dial.width * 0.43
                color: root.accent
                turn: root.second / 60
            }

            Rectangle {
                anchors.centerIn: parent
                width: Math.max(5, dial.width * 0.07)
                height: width
                radius: width / 2
                color: root.accent
                antialiasing: true
            }
        }
    }

    Component {
        id: boldDial

        Rectangle {
            id: dial

            readonly property color hands: WorldClock.inkOn(color)

            radius: width / 2
            color: root.moment.night ? Qt.darker(root.accent, 2.1) : root.accent
            antialiasing: true

            Ticks {
                model: 4
                length: dial.width * 0.055
                thickness: dial.width * 0.055
                inset: dial.width * 0.06
                color: Qt.alpha(dial.hands, 0.55)
            }

            Hand {
                width: dial.width * 0.085
                height: dial.width * 0.27
                color: dial.hands
                turn: root.moment.hour / 12
            }

            Hand {
                width: dial.width * 0.085
                height: dial.width * 0.4
                color: Qt.alpha(dial.hands, 0.72)
                turn: root.moment.minutes / 60
            }

            Rectangle {
                anchors.centerIn: parent
                width: dial.width * 0.035
                height: width
                radius: width / 2
                color: dial.color
                antialiasing: true
            }
        }
    }

    Component {
        id: trackDial

        Item {
            id: dial

            Ticks {
                model: dial.width < 80 ? 30 : 60
                length: dial.width * 0.075
                thickness: Math.max(1.2, dial.width * 0.016)
                color: Qt.alpha(root.ink, 0.2)
                passedColor: root.accent
                passed: Math.floor(root.moment.minutes * count / 60) + 1
            }

            Hand {
                width: Math.max(2.4, dial.width * 0.04)
                height: dial.width * 0.22
                color: root.ink
                turn: root.moment.hour / 12
            }

            Hand {
                width: Math.max(2, dial.width * 0.026)
                height: dial.width * 0.36
                color: root.ink
                turn: root.moment.minutes / 60
            }

            Rectangle {
                anchors.centerIn: parent
                width: Math.max(4, dial.width * 0.06)
                height: width
                radius: width / 2
                color: root.accent
                antialiasing: true
            }
        }
    }

    Component {
        id: ringDial

        Ring {
            id: dial

            value: root.moment.hour / 24
            thickness: Math.max(4, width * 0.075)
            color: root.accent
            track: Qt.alpha(root.ink, 0.12)

            Column {
                anchors.centerIn: parent

                Symbol {
                    visible: dial.width >= 84
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: root.moment.night ? "bedtime" : "clear_day"
                    size: Math.round(dial.width * 0.13)
                    color: root.accent
                }

                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: `${WorldClock.hoursText(root.moment)}:${WorldClock.minutesText(root.moment)}`
                    color: root.ink
                    font.family: root.numerals
                    font.pixelSize: Math.max(11, Math.round(dial.width * 0.235))
                    font.weight: Font.DemiBold
                }
            }
        }
    }

    Component {
        id: digitalFace

        Item {
            id: digital

            // Figures are 0.7 of the font size tall and are placed by that height, without the font's own margins.
            readonly property int span: Math.floor(root.piled
                ? Math.min(height / 1.56, width / 1.22) : Math.min(height / 0.7, width / 2.6))
            readonly property real foot: root.beside || !root.labelled ? (height + span * 0.7) / 2 : height

            Figures {
                y: digital.foot - baselineOffset - (root.piled ? digital.span * 0.86 : 0)
                x: root.beside ? parent.width - width : root.labelled ? -digital.span * 0.04 : (parent.width - width) / 2
                span: digital.span
                text: root.piled ? WorldClock.hoursText(root.moment).padStart(2, "0")
                    : `${WorldClock.hoursText(root.moment)}<font color="${root.accent}">:</font>${WorldClock.minutesText(root.moment)}`
            }

            Figures {
                visible: root.piled
                x: -digital.span * 0.04
                y: digital.foot - baselineOffset
                span: digital.span
                text: WorldClock.minutesText(root.moment)
                color: root.accent
            }
        }
    }

    Component {
        id: flipFace

        Item {
            id: flip

            readonly property real gap: Math.max(3, Math.min(width * 0.03, 8))
            readonly property real tile: Math.min((width - gap) / 2, height / 0.92)
            readonly property real tall: Math.min(height, tile * (root.labelled ? 1.5 : 1.12))

            Row {
                y: (parent.height - height) / (root.beside || !root.labelled ? 2 : 1)
                x: root.beside ? parent.width - width : root.labelled ? 0 : (parent.width - width) / 2
                spacing: flip.gap

                Repeater {
                    model: [WorldClock.hoursText(root.moment), WorldClock.minutesText(root.moment)]

                    Rectangle {
                        required property string modelData

                        width: flip.tile
                        height: flip.tall
                        radius: Math.min(flip.tile, flip.tall) * 0.18
                        color: root.accent

                        Rectangle {
                            width: parent.width
                            height: parent.height / 2
                            topLeftRadius: parent.radius
                            topRightRadius: parent.radius
                            color: Qt.rgba(1, 1, 1, 0.14)
                        }

                        Text {
                            anchors.centerIn: parent
                            text: parent.modelData
                            color: WorldClock.inkOn(root.accent)
                            font.family: root.numerals
                            font.pixelSize: Math.floor(Math.min(flip.tile * 0.66, flip.tall * 0.8))
                            font.weight: Font.Bold
                        }

                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width
                            height: Math.max(1, Math.min(2, flip.tile * 0.025))
                            color: Qt.rgba(0, 0, 0, 0.3)
                        }
                    }
                }
            }
        }
    }

    Component {
        id: dotsFace

        Item {
            id: dots

            // Five columns by seven rows for each figure.
            readonly property var glyphs: [
                "01110100011000110001100011000101110", "00100011000010000100001000010001110", "01110100010000100010001000100011111",
                "11111000100010000010000011000101110", "00010001100101010010111110001000010", "11111100001111000001000011000101110",
                "00110010001000011110100011000101110", "11111000010001000100010000100001000", "01110100011000101110100011000101110",
                "01110100011000101111000010001001100"
            ]
            readonly property string text: WorldClock.hoursText(root.moment).padStart(2, root.piled ? "0" : " ") + WorldClock.minutesText(root.moment)
            readonly property int columns: root.piled ? 11 : 25
            readonly property int lines: root.piled ? 16 : 7
            readonly property real pitch: Math.min(width / (columns - 0.2), height / (lines - 0.2))

            Item {
                y: (parent.height - height) / (root.beside || !root.labelled ? 2 : 1)
                x: root.beside ? parent.width - width : root.labelled ? 0 : (parent.width - width) / 2
                width: dots.pitch * (dots.columns - 0.2)
                height: dots.pitch * (dots.lines - 0.2)

                Repeater {
                    model: 4

                    Item {
                        id: figure

                        required property int index
                        readonly property string bits: dots.glyphs[dots.text[index]] ?? ""

                        x: dots.pitch * (root.piled ? index % 2 * 6 : index * 6 + (index > 1 ? 2 : 0))
                        y: root.piled && index > 1 ? dots.pitch * 9 : 0

                        Repeater {
                            model: 35

                            Rectangle {
                                required property int index
                                readonly property bool lit: figure.bits[index] === "1"

                                x: index % 5 * dots.pitch
                                y: Math.floor(index / 5) * dots.pitch
                                width: dots.pitch * 0.8
                                height: width
                                radius: width / 2
                                antialiasing: true
                                color: lit ? (figure.index > 1 ? root.accent : root.ink) : Qt.alpha(root.ink, 0.09)
                            }
                        }
                    }
                }

                Repeater {
                    model: root.piled ? [] : [2, 4]

                    Rectangle {
                        required property int modelData

                        x: dots.pitch * 12
                        y: dots.pitch * modelData
                        width: dots.pitch * 0.8
                        height: width
                        radius: width / 2
                        antialiasing: true
                        color: root.accent
                    }
                }
            }
        }
    }

    Loader {
        id: face

        readonly property real side: root.across
            ? Math.min(root.height, root.width * 0.5)
            : Math.min(root.width, root.height - root.labelHeight)

        visible: root.style !== "sky"
        active: visible
        x: root.analog ? (root.across ? 0 : (root.width - side) / 2) : root.width - width
        y: root.analog ? (root.height - root.labelHeight - side) / 2 : (root.height - height) / (root.beside ? 2 : 1)
        width: root.analog ? side : root.beside ? root.width * 0.6 : root.width
        height: root.analog ? side : root.beside ? root.height * 0.8 : root.height - root.captionSpace
        sourceComponent: ({
            bold: boldDial,
            track: trackDial,
            ring: ringDial,
            digital: digitalFace,
            flip: flipFace,
            dots: dotsFace
        })[root.style] ?? classicDial
    }

    Column {
        id: label

        visible: root.labelled && root.analog
        x: root.across ? face.width + (root.roomy ? 14 : 9) : 0
        y: root.across ? (root.height - height) / 2 : face.y + face.height + root.labelHeight - height
        width: root.width - x
        spacing: root.across && root.roomy ? 3 : 1

        Text {
            width: parent.width
            horizontalAlignment: root.across ? Text.AlignLeft : Text.AlignHCenter
            text: root.name
            color: root.ink
            font.pixelSize: root.across ? Math.max(12, Math.min(20, Math.round(root.height * 0.2))) : root.width < 60 ? 11 : 13
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        Text {
            visible: root.across ? root.height >= 44 : root.roomy
            width: parent.width
            horizontalAlignment: root.across ? Text.AlignLeft : Text.AlignHCenter
            text: root.note
            color: root.dim
            font.pixelSize: root.across && root.roomy ? 13 : 11
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }

    // The name of a written time: a line above it, or two beside it.
    Item {
        id: caption

        readonly property bool fits: title.implicitWidth + 8 + remark.implicitWidth <= root.width

        visible: root.labelled && root.written
        y: root.beside ? (root.height - height) / 2 : 0
        width: root.beside ? root.width * 0.4 - 6 : root.width
        height: root.beside && remark.visible ? remark.y + remark.height : title.height

        Text {
            id: title

            width: Math.min(implicitWidth, parent.width)
            text: root.name
            color: root.ink
            font.pixelSize: root.beside ? Math.max(13, Math.min(18, Math.round(root.height * 0.3))) : root.nameSize
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        Text {
            id: remark

            visible: root.beside ? root.height >= 40 : caption.fits
            x: root.beside ? 0 : parent.width - width
            y: root.beside ? title.height : title.baselineOffset - baselineOffset
            width: root.beside ? parent.width : implicitWidth
            text: root.note
            color: root.dim
            font.pixelSize: Math.max(11, title.font.pixelSize - 3)
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }
    }

    // The sky style is a scene of its own: the light over that city right now.
    Loader {
        anchors.fill: parent
        active: root.style === "sky"

        sourceComponent: Rectangle {
            id: scene

            readonly property var tones: WorldClock.sky(root.moment.hour)
            readonly property real along: root.moment.night
                ? ((root.moment.hour + 6) % 24) / 12
                : (root.moment.hour - 6) / 12
            readonly property real pad: Math.min(16, 5 + width * 0.06)

            radius: root.corner
            antialiasing: true
            gradient: Gradient {
                GradientStop {
                    position: 0
                    color: scene.tones[0]
                }
                GradientStop {
                    position: 1
                    color: scene.tones[1]
                }
            }

            Repeater {
                model: root.moment.night ? 9 : 0

                Rectangle {
                    required property int index

                    x: scene.width * (0.08 + (index * 0.37) % 0.86)
                    y: scene.height * (0.24 + (index * 0.23) % 0.38)
                    width: index % 3 ? 1.5 : 2.4
                    height: width
                    radius: width / 2
                    antialiasing: true
                    color: Qt.rgba(1, 1, 1, index % 2 ? 0.45 : 0.8)
                }
            }

            Rectangle {
                id: orb

                x: scene.width * (0.14 + 0.72 * scene.along) - width / 2
                y: scene.height * (0.56 - 0.3 * Math.sin(Math.PI * scene.along)) - height / 2
                width: Math.max(9, Math.min(scene.width, scene.height) * 0.17)
                height: width
                radius: width / 2
                antialiasing: true
                color: root.moment.night ? "#f2f2f3" : "#fff3c4"

                Rectangle {
                    z: -1
                    anchors.centerIn: parent
                    width: parent.width * 1.9
                    height: width
                    radius: width / 2
                    antialiasing: true
                    color: Qt.alpha(orb.color, 0.22)
                }
            }

            Text {
                visible: root.labelled
                x: scene.pad
                y: scene.pad - 2
                width: scene.width - scene.pad * 2
                text: root.name
                color: "#ffffff"
                font.pixelSize: scene.width < 80 ? 11 : scene.width < 110 ? 12 : 14
                font.weight: Font.DemiBold
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }

            Column {
                visible: root.labelled
                anchors.left: parent.left
                anchors.bottom: parent.bottom
                anchors.leftMargin: scene.pad
                anchors.bottomMargin: scene.pad - 3

                Text {
                    readonly property int span: Math.floor(Math.min(scene.height * 0.36, (scene.width - scene.pad * 2) / 2.6, 64))

                    text: `${WorldClock.hoursText(root.moment)}:${WorldClock.minutesText(root.moment)}`
                    color: "#ffffff"
                    font.family: root.numerals
                    font.pixelSize: span
                    font.weight: Font.DemiBold
                    font.letterSpacing: -span * 0.02
                }

                Text {
                    visible: scene.height >= 96
                    text: root.note
                    color: Qt.rgba(1, 1, 1, 0.82)
                    font.pixelSize: 11
                    textFormat: Text.PlainText
                }
            }
        }
    }

    component Figures: Text {
        property int span

        textFormat: Text.StyledText
        color: root.ink
        font.family: root.numerals
        font.pixelSize: Math.max(1, span)
        font.weight: Font.DemiBold
        font.letterSpacing: -span * 0.03
    }

    component Hand: Rectangle {
        property real turn

        x: (parent.width - width) / 2
        y: parent.height / 2 - height + width / 2
        radius: width / 2
        antialiasing: true
        transform: Rotation {
            origin.x: width / 2
            origin.y: height - width / 2
            angle: turn * 360
        }
    }

    component Ticks: Repeater {
        id: ticks

        property real length
        property real thickness
        property real inset: 0
        property color color
        property color passedColor: color
        property int passed: 0

        delegate: Item {
            required property int index

            anchors.fill: parent
            rotation: index * 360 / ticks.count

            Rectangle {
                x: (parent.width - width) / 2
                y: ticks.inset
                width: ticks.thickness
                height: ticks.length
                radius: width / 2
                antialiasing: true
                color: parent.index < ticks.passed ? ticks.passedColor : ticks.color
            }
        }
    }
}
