pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Controls.Basic
import Quickshell
import Caelestia.I18n
import qs.services

// Live editor for a clock widget: every change shows on the card at once.
Item {
    id: root

    required property var entry

    // The clock being styled; -1 styles all of them.
    property int selected: -1
    property bool picking: false
    // Which colour the sliders are changing: "color", "background" or none.
    property string tuning: ""
    // The entry while a slider is being dragged, before it is saved.
    property var pending: null

    readonly property var shown: pending ?? entry
    readonly property bool local: entry?.kind === "clock"
    readonly property var clocks: WorldClock.clocksOf(shown)
    readonly property var subject: clocks[Math.max(0, selected)] ?? clocks[0]
    readonly property string background: shown?.background ?? "auto"
    readonly property color tuned: {
        const value = tuning === "background" ? background : subject.color;
        return value.startsWith("#") ? value : WorldClock.backgroundOf(value)?.from ?? Quiet.accent;
    }

    signal changed(var patch)
    signal closed

    function styled(patch: var): var {
        return clocks.map((clock, index) => selected < 0 || index === selected ? Object.assign({}, clock, patch) : clock);
    }

    function choose(patch: var): void {
        changed({ clocks: styled(patch) });
    }

    function addCity(city: string): void {
        const { style, color } = clocks[clocks.length - 1];
        picking = false;
        changed({ clocks: [...clocks, { city, style, color }] });
    }

    function removeCity(index: int): void {
        selected = -1;
        changed({ clocks: clocks.filter((clock, other) => other !== index) });
    }

    function tune(hue: real, light: real): void {
        const value = `${Qt.hsla(hue, 0.72, light, 1)}`;
        pending = Object.assign({}, entry, tuning === "background" ? { background: value } : { clocks: styled({ color: value }) });
    }

    function settle(): void {
        if (pending)
            changed({ clocks: clocks, background: background });
        pending = null;
    }

    width: 752
    height: 456

    RectangularShadow {
        anchors.fill: frame
        radius: frame.radius
        blur: 40
        spread: -6
        offset.y: 14
        color: Quiet.light ? Qt.alpha("#0a1630", 0.22) : Qt.rgba(0, 0, 0, 0.58)
    }

    Rectangle {
        id: frame

        anchors.fill: parent
        radius: 26
        color: Quiet.panel
        border.width: 1
        border.color: Quiet.floatingLine

        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
            onWheel: wheel => wheel.accepted = true
        }
    }

    Rectangle {
        id: stage

        x: 14
        y: 14
        width: 392
        height: root.height - 28
        radius: 18
        color: Quiet.field

        WidgetCard {
            anchors.horizontalCenter: parent.horizontalCenter
            y: (parent.height - 44 - height) / 2 + 4
            width: implicitWidth
            height: implicitHeight
            enabled: false
            wkey: root.entry?.kind ?? "clock"
            size: root.entry?.size ?? "small"
            entry: root.shown
            highlighted: root.selected < 0 || root.clocks.length < 2 ? "" : root.subject.city
        }

        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 10
            spacing: 6

            Repeater {
                model: WidgetHub.itemByKey(root.entry?.kind ?? "clock")?.sizes ?? []

                Chip {
                    required property string modelData

                    text: modelData === "large" ? Tr.tr("Large") : modelData === "medium" ? Tr.tr("Medium") : Tr.tr("Small")
                    active: (root.entry?.size ?? "small") === modelData
                    onPicked: root.changed({ size: modelData })
                }
            }
        }
    }

    Column {
        id: controls

        visible: !root.picking
        x: stage.x + stage.width + 18
        y: 18
        width: root.width - x - 18
        spacing: 16

        Flow {
            visible: !root.local
            width: parent.width
            spacing: 6

            Chip {
                visible: root.clocks.length > 1
                text: Tr.trCtx("All", "all clocks")
                active: root.selected < 0
                onPicked: root.selected = -1
            }

            Repeater {
                model: root.clocks.length

                Chip {
                    required property int index

                    text: WorldClock.cityName(root.clocks[index]?.city ?? "")
                    active: root.selected === index
                    removable: root.clocks.length > 1
                    onPicked: root.selected = index
                    onRemoved: root.removeCity(index)
                }
            }

            Rectangle {
                visible: root.clocks.length < WorldClock.maxClocks
                width: 28
                height: 28
                radius: 14
                color: addMouse.containsMouse ? Quiet.pressed : Quiet.selected

                Symbol {
                    anchors.centerIn: parent
                    text: "add"
                    size: 18
                    color: Quiet.ink
                }

                MouseArea {
                    id: addMouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: {
                        search.text = "";
                        root.picking = true;
                        search.forceActiveFocus();
                    }
                }
            }
        }

        Grid {
            columns: 4
            spacing: 6

            Repeater {
                model: WorldClock.styles

                Rectangle {
                    id: sample

                    required property string modelData

                    width: (controls.width - 18) / 4
                    height: 68
                    radius: 14
                    color: sampleMouse.containsMouse ? Quiet.selected : Quiet.field
                    border.width: root.subject.style === modelData ? 2 : 0
                    border.color: Quiet.accent

                    ClockFace {
                        anchors.centerIn: parent
                        width: 52
                        height: 52
                        corner: 12
                        labelled: false
                        style: sample.modelData
                        accent: root.subject.color === "auto" ? Quiet.ink : root.subject.color
                        moment: ({ hours: 10, minutes: 9, hour: sample.modelData === "sky" ? 17.7 : 10.15, night: false })
                    }

                    MouseArea {
                        id: sampleMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.choose({ style: sample.modelData })
                    }
                }
            }
        }

        Row {
            enabled: root.subject.style !== "sky"
            opacity: enabled ? 1 : 0.3
            spacing: (controls.width - 280) / 9

            Repeater {
                model: WorldClock.colors

                ColorWell {
                    required property string modelData

                    width: 28
                    height: 28
                    from: modelData === "auto" ? Quiet.ink : modelData
                    chosen: root.tuning !== "color" && root.subject.color === modelData
                    onPicked: {
                        root.tuning = "";
                        root.choose({ color: modelData });
                    }
                }
            }

            ColorWell {
                width: 28
                height: 28
                custom: true
                chosen: root.tuning === "color" || !WorldClock.colors.includes(root.subject.color)
                onPicked: root.tuning = root.tuning === "color" ? "" : "color"
            }
        }

        Row {
            spacing: (controls.width - 280) / 9

            Repeater {
                model: WorldClock.backgrounds

                ColorWell {
                    required property var modelData

                    width: 28
                    height: 36
                    radius: 9
                    from: modelData.from ?? (Quiet.light ? "#ffffff" : "#262b38")
                    to: modelData.to ?? (Quiet.light ? "#dfe4ec" : "#171a23")
                    chosen: root.tuning !== "background" && root.background === modelData.id
                    onPicked: {
                        root.tuning = "";
                        root.changed({ background: modelData.id });
                    }
                }
            }

            ColorWell {
                width: 28
                height: 36
                radius: 9
                custom: true
                chosen: root.tuning === "background" || root.background.startsWith("#")
                onPicked: root.tuning = root.tuning === "background" ? "" : "background"
            }
        }

        Column {
            visible: root.tuning !== ""
            width: parent.width
            spacing: 10

            ColorSlider {
                id: hue

                width: parent.width
                value: Math.max(0, root.tuned.hslHue)
                knob: Qt.hsla(value, 0.8, 0.55, 1)
                onMoved: value => root.tune(Math.min(value, 0.999), Math.max(0.1, Math.min(0.95, root.tuned.hslLightness)))
                onSettled: root.settle()

                gradient: Gradient {
                    orientation: Gradient.Horizontal

                    GradientStop {
                        position: 0
                        color: "#f24b4b"
                    }
                    GradientStop {
                        position: 0.167
                        color: "#f2f24b"
                    }
                    GradientStop {
                        position: 0.333
                        color: "#4bf24b"
                    }
                    GradientStop {
                        position: 0.5
                        color: "#4bf2f2"
                    }
                    GradientStop {
                        position: 0.667
                        color: "#4b4bf2"
                    }
                    GradientStop {
                        position: 0.833
                        color: "#f24bf2"
                    }
                    GradientStop {
                        position: 1
                        color: "#f24b4b"
                    }
                }
            }

            ColorSlider {
                width: parent.width
                value: Math.max(0, Math.min(1, (root.tuned.hslLightness - 0.1) / 0.85))
                knob: root.tuned
                onMoved: value => root.tune(hue.value, 0.1 + 0.85 * value)
                onSettled: root.settle()

                gradient: Gradient {
                    orientation: Gradient.Horizontal

                    GradientStop {
                        position: 0
                        color: Qt.hsla(hue.value, 0.72, 0.1, 1)
                    }
                    GradientStop {
                        position: 0.5
                        color: Qt.hsla(hue.value, 0.72, 0.525, 1)
                    }
                    GradientStop {
                        position: 1
                        color: Qt.hsla(hue.value, 0.72, 0.95, 1)
                    }
                }
            }
        }
    }

    Column {
        visible: root.picking
        x: controls.x
        y: controls.y
        width: controls.width
        spacing: 8

        Row {
            width: parent.width
            spacing: 6

            Rectangle {
                width: 34
                height: 34
                radius: 17
                color: backMouse.containsMouse ? Quiet.selected : "transparent"

                Symbol {
                    anchors.centerIn: parent
                    text: "arrow_back"
                    size: 20
                    color: Quiet.ink
                }

                MouseArea {
                    id: backMouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.picking = false
                }
            }

            Rectangle {
                width: parent.width - 40
                height: 34
                radius: 17
                color: Quiet.field
                border.width: 1
                border.color: search.activeFocus ? Quiet.accent : Quiet.line

                Text {
                    visible: search.text.length === 0
                    x: 14
                    anchors.verticalCenter: parent.verticalCenter
                    text: Tr.tr("Search cities")
                    color: Quiet.dim
                    font.pixelSize: 13
                }

                TextInput {
                    id: search

                    anchors.fill: parent
                    anchors.leftMargin: 14
                    anchors.rightMargin: 14
                    verticalAlignment: TextInput.AlignVCenter
                    color: Quiet.ink
                    selectionColor: Quiet.accent
                    selectedTextColor: "#ffffff"
                    font.pixelSize: 13
                    clip: true
                    Keys.onReturnPressed: {
                        if (cityList.count > 0)
                            root.addCity(cityList.model[0]);
                    }
                }
            }
        }

        ListView {
            id: cityList

            width: parent.width
            height: root.height - 78
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            model: WorldClock.matchingCities(search.text).filter(city => !root.clocks.some(clock => clock.city === city))
            ScrollBar.vertical: ScrollBar {
                width: 5
            }

            delegate: Rectangle {
                id: cityRow

                required property string modelData
                readonly property var moment: WorldClock.at(modelData, WorldClock.minute)

                width: ListView.view.width
                height: 38
                radius: 10
                color: cityMouse.containsMouse ? Quiet.selected : "transparent"

                Text {
                    x: 12
                    anchors.verticalCenter: parent.verticalCenter
                    text: WorldClock.cityName(cityRow.modelData)
                    color: Quiet.ink
                    font.pixelSize: 14
                    textFormat: Text.PlainText
                }

                Text {
                    anchors.right: clockText.left
                    anchors.rightMargin: 10
                    anchors.verticalCenter: parent.verticalCenter
                    text: WorldClock.aheadText(cityRow.moment)
                    color: Quiet.dim
                    font.pixelSize: 12
                }

                Text {
                    id: clockText

                    anchors.right: parent.right
                    anchors.rightMargin: 14
                    anchors.verticalCenter: parent.verticalCenter
                    text: `${WorldClock.hoursText(cityRow.moment)}:${WorldClock.minutesText(cityRow.moment)}`
                    color: Quiet.ink
                    font.family: "Google Sans Flex"
                    font.pixelSize: 15
                    font.weight: Font.Medium
                }

                MouseArea {
                    id: cityMouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.addCity(cityRow.modelData)
                }
            }
        }
    }

    Rectangle {
        visible: !root.picking
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 18
        width: doneText.implicitWidth + 36
        height: 34
        radius: 17
        color: Quiet.accent

        Text {
            id: doneText

            anchors.centerIn: parent
            text: Tr.trCtx("Done", "button")
            color: "#ffffff"
            font.pixelSize: 13
            font.weight: Font.DemiBold
        }

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.closed()
        }
    }

    component Chip: Rectangle {
        id: chip

        property string text
        property bool active: false
        property bool removable: false

        signal picked
        signal removed

        width: chipText.implicitWidth + (removable ? 40 : 24)
        height: 28
        radius: 14
        color: active ? Quiet.accent : chipMouse.containsMouse ? Quiet.pressed : Quiet.selected

        Text {
            id: chipText

            x: 12
            anchors.verticalCenter: parent.verticalCenter
            text: chip.text
            color: chip.active ? "#ffffff" : Quiet.ink
            font.pixelSize: 13
            font.weight: Font.Medium
            textFormat: Text.PlainText
        }

        MouseArea {
            id: chipMouse

            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: chip.picked()
        }

        Symbol {
            visible: chip.removable
            anchors.right: parent.right
            anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            text: "close"
            size: 15
            color: chip.active ? "#ffffff" : Quiet.dim

            MouseArea {
                anchors.fill: parent
                anchors.margins: -5
                cursorShape: Qt.PointingHandCursor
                onClicked: chip.removed()
            }
        }
    }
}
