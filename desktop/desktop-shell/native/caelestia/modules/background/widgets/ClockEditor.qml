pragma ComponentBehavior: Bound

import QtQuick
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
    // The clock whose city is being chosen; -1 adds one.
    property int replacing: -1
    // Opened only to change a city, so choosing one is all there is to do.
    property bool brief: false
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

    function begin(clock: int, city: bool): void {
        selected = clock;
        tuning = "";
        picking = false;
        brief = city;
        if (city)
            pickCity(clock);
    }

    function pickCity(clock: int): void {
        replacing = clock;
        search.text = "";
        picking = true;
        cityList.positionViewAtBeginning();
        search.forceActiveFocus();
    }

    function useCity(city: string): void {
        const { style, color } = clocks[clocks.length - 1];
        picking = false;
        changed({
            clocks: replacing < 0 ? [...clocks, { city, style, color }]
                : clocks.map((clock, index) => index === replacing ? Object.assign({}, clock, { city }) : clock)
        });
        if (brief)
            closed();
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
    height: 508
    onPickingChanged: {
        if (!picking)
            forceActiveFocus();
    }
    Keys.onEscapePressed: {
        if (picking && !brief)
            picking = false;
        else
            closed();
    }

    Rectangle {
        id: stage

        x: 14
        y: 14
        width: 392
        height: root.height - 28
        radius: 18
        color: Quiet.field

        MouseArea {
            anchors.fill: parent
            onClicked: root.selected = -1
        }

        WidgetCard {
            id: preview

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

        MouseArea {
            anchors.fill: preview
            enabled: root.clocks.length > 1
            cursorShape: Qt.PointingHandCursor
            onClicked: mouse => root.selected = preview.clockAt(mouse.x, mouse.y)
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
        spacing: 14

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
                    onPicked: root.selected = index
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
                    onClicked: root.pickCity(-1)
                }
            }
        }

        // The chosen clock's city: press it to choose another.
        Row {
            id: place

            readonly property var moment: WorldClock.at(root.subject.city, WorldClock.minute)

            visible: !root.local && (root.selected >= 0 || root.clocks.length === 1)
            spacing: 6

            Rectangle {
                width: controls.width - (remove.visible ? remove.width + place.spacing : 0)
                height: 36
                radius: 10
                color: placeMouse.containsMouse ? Quiet.selected : Quiet.field
                border.width: 1
                border.color: Quiet.line

                Text {
                    x: 12
                    width: parent.width - x - ahead.width - 44
                    anchors.verticalCenter: parent.verticalCenter
                    text: WorldClock.cityName(root.subject.city)
                    color: Quiet.ink
                    font.pixelSize: 14
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }

                Text {
                    id: ahead

                    anchors.right: parent.right
                    anchors.rightMargin: 36
                    anchors.verticalCenter: parent.verticalCenter
                    text: WorldClock.aheadText(place.moment)
                    color: Quiet.dim
                    font.pixelSize: 12
                }

                Symbol {
                    anchors.right: parent.right
                    anchors.rightMargin: 9
                    anchors.verticalCenter: parent.verticalCenter
                    text: "expand_more"
                    size: 20
                    color: Quiet.dim
                }

                MouseArea {
                    id: placeMouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.pickCity(Math.max(0, root.selected))
                }
            }

            Rectangle {
                id: remove

                visible: root.clocks.length > 1
                width: 36
                height: 36
                radius: 10
                color: removeMouse.containsMouse ? Quiet.selected : Quiet.field
                border.width: 1
                border.color: Quiet.line

                Symbol {
                    anchors.centerIn: parent
                    text: "delete"
                    size: 18
                    color: Quiet.dim
                }

                MouseArea {
                    id: removeMouse

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.removeCity(root.selected)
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
                    from: modelData.from ?? (Quiet.light ? "#ffffff" : "#2b2b2d")
                    to: modelData.to ?? (Quiet.light ? "#e3e3e4" : "#1a1a1c")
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
                    onClicked: root.picking = root.brief = false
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
                            root.useCity(cityList.model[0]);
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
                    onClicked: root.useCity(cityRow.modelData)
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

        signal picked

        width: chipText.implicitWidth + 24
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
    }
}
