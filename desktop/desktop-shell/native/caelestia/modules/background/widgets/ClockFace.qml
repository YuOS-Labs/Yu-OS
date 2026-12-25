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
    // Leaves room for a dial, so names line up with the round clocks beside this one.
    property bool besideDial: false
    property real corner: 16

    readonly property bool analog: ["classic", "bold", "track", "ring"].includes(style)
    readonly property bool across: labelled && width > height * 1.35
    readonly property bool roomy: height >= 96
    readonly property string numerals: "Google Sans Flex"
    readonly property real labelHeight: labelled && !across ? label.height + (roomy ? 8 : 3) : 0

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
            Text {
                readonly property int span: Math.floor(Math.min(parent.height * 0.92, parent.width / 2.65))

                anchors.verticalCenter: parent.verticalCenter
                x: root.across ? parent.width - width : root.labelled ? 0 : (parent.width - width) / 2
                text: `${WorldClock.hoursText(root.moment)}<font color="${root.accent}">:</font>${WorldClock.minutesText(root.moment)}`
                textFormat: Text.StyledText
                color: root.ink
                font.family: root.numerals
                font.pixelSize: span
                font.weight: Font.DemiBold
                font.letterSpacing: -span * 0.03
            }
        }
    }

    Component {
        id: flipFace

        Item {
            id: flip

            readonly property real gap: Math.max(3, width * 0.04)
            readonly property real tile: Math.min((width - gap) / 2, height / 1.12)

            Row {
                anchors.verticalCenter: parent.verticalCenter
                x: (parent.width - width) / (root.across ? 1 : 2)
                spacing: flip.gap

                Repeater {
                    model: [WorldClock.hoursText(root.moment), WorldClock.minutesText(root.moment)]

                    Rectangle {
                        required property string modelData

                        width: flip.tile
                        height: flip.tile * 1.12
                        radius: flip.tile * 0.2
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
                            font.pixelSize: Math.floor(flip.tile * 0.68)
                            font.weight: Font.Bold
                        }

                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width
                            height: Math.max(1, flip.tile * 0.025)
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
            readonly property string text: WorldClock.hoursText(root.moment).padStart(2, " ") + WorldClock.minutesText(root.moment)
            readonly property real pitch: Math.min(width / 25, height / 7)

            Item {
                anchors.verticalCenter: parent.verticalCenter
                x: (parent.width - width) / (root.across ? 1 : 2)
                width: dots.pitch * 25
                height: dots.pitch * 7

                Repeater {
                    model: 4

                    Item {
                        id: figure

                        required property int index
                        readonly property string bits: dots.glyphs[dots.text[index]] ?? ""

                        x: dots.pitch * (index * 6 + (index > 1 ? 2 : 0))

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
                    model: [2, 4]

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
        readonly property real slot: root.besideDial && !root.across ? side : height
        readonly property real slotTop: (root.height - root.labelHeight - slot) / 2

        visible: root.style !== "sky"
        active: visible
        x: root.analog ? (root.across ? 0 : (root.width - side) / 2) : root.width - width
        y: slotTop + (slot - height) / 2
        width: root.analog ? side : root.width * (root.across ? 0.56 : 1)
        height: root.analog ? side : Math.min(root.height - root.labelHeight, width * ({ dots: 0.3, digital: 0.42 }[root.style] ?? 0.56))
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

        readonly property bool centered: !root.across && root.style !== "digital"

        visible: root.labelled && root.style !== "sky"
        x: root.across && root.analog ? face.width + 14 : 0
        y: root.across ? (root.height - height) / 2 : face.slotTop + face.slot + root.labelHeight - height
        width: root.across ? root.width - face.width - (root.analog ? 14 : 6) : root.width
        spacing: 1

        Text {
            width: parent.width
            horizontalAlignment: label.centered ? Text.AlignHCenter : Text.AlignLeft
            text: root.name
            color: root.ink
            font.pixelSize: root.across && root.roomy ? 16 : root.width < 60 ? 11 : 12
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            textFormat: Text.PlainText
        }

        Text {
            visible: root.across ? root.height >= 44 : root.roomy
            width: parent.width
            horizontalAlignment: label.centered ? Text.AlignHCenter : Text.AlignLeft
            text: root.note
            color: root.dim
            font.pixelSize: root.across && root.roomy ? 12 : 11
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
