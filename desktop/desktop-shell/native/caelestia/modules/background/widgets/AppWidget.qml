pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.I18n
import qs.services

// Any App's widget: its snapshot drawn as a picture, a headline and a short list.
Face {
    id: root

    property var snapshot: null
    property string error: ""

    // Rows the user just switched, until the App answers with a new snapshot.
    property var flipped: ({})

    // The gallery's sample stands in for the picture while the App is still answering.
    readonly property var look: snapshot?.symbol ? snapshot : WidgetHub.sampleSnapshot(info?.key ?? "")
    readonly property string symbol: look.symbol ?? ""
    readonly property color tint: Qt.lighter(look.tint ?? Quiet.accent, Quiet.light ? 1 : 1.2)
    readonly property bool large: size === "large"
    readonly property bool agenda: Boolean(look.days)
    readonly property bool gauged: snapshot?.percent !== undefined
    readonly property bool listed: (snapshot?.items?.length ?? 0) > 0
    readonly property string headline: snapshot
        ? WidgetHub.headlineFor(info?.label ?? "", snapshot, info?.appName ?? "")
        : error ? Tr.tr("Unavailable") : Tr.tr("Loading...")
    readonly property string subline: snapshot ? WidgetHub.sublineFor(info?.label ?? "", snapshot) : error
    readonly property bool figure: /^[\d:.,]+\s*%?$/.test(headline)
    readonly property var actions: (snapshot?.actions ?? []).filter(action => info?.actions?.some(item => item.id === action.id))

    signal opened(string uri)
    signal invoked(var action)

    onSnapshotChanged: flipped = {}

    Loader {
        active: root.agenda && root.wide
        x: root.width - width - 16
        y: root.large ? 16 : (root.height - height) / 2

        sourceComponent: Grid {
            id: month

            readonly property date first: new Date(Time.date.getFullYear(), Time.date.getMonth(), 1)
            readonly property int lead: (first.getDay() - Tr.locale.firstDayOfWeek + 7) % 7
            readonly property int length: new Date(Time.date.getFullYear(), Time.date.getMonth() + 1, 0).getDate()

            columns: 7

            Repeater {
                model: month.lead + month.length

                Rectangle {
                    id: date

                    required property int index
                    readonly property int day: index - month.lead + 1
                    readonly property bool today: day === Time.date.getDate()

                    width: 24
                    height: 24
                    radius: 12
                    color: today ? root.tint : "transparent"

                    Text {
                        visible: date.day > 0
                        anchors.centerIn: parent
                        anchors.verticalCenterOffset: date.today ? 0 : -2
                        text: date.day
                        color: date.today ? "#ffffff" : date.day < Time.date.getDate() ? Qt.alpha(root.dim, 0.6) : root.ink
                        font.pixelSize: 12
                        font.weight: date.today ? Font.Bold : Font.Medium
                    }

                    Rectangle {
                        visible: !date.today && (root.snapshot?.days ?? []).includes(date.day)
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: 2
                        width: 4
                        height: 4
                        radius: 2
                        color: root.tint
                    }
                }
            }
        }
    }

    // With nothing to list, a wide card shows its picture faintly.
    Item {
        visible: root.wide && !root.listed && !root.agenda && root.snapshot !== null
        x: root.width - width - 22
        y: (root.height - height) / 2
        width: 96
        height: 96

        Symbol {
            visible: root.symbol !== ""
            anchors.centerIn: parent
            text: root.symbol
            size: 96
            color: Qt.alpha(root.tint, 0.16)
        }

        Image {
            visible: root.symbol === ""
            anchors.fill: parent
            source: root.info?.iconSource ?? ""
            sourceSize: Qt.size(192, 192)
            opacity: 0.32
        }
    }

    Item {
        id: lead

        x: 16
        y: 16
        width: root.wide && !root.agenda && (root.large || !root.listed) ? root.width - 32 : 140
        height: root.large ? (root.agenda ? 144 : 46) : root.height - 32

        // Today's date stands in for a calendar's picture.
        Column {
            visible: root.agenda
            spacing: -3

            Text {
                text: Time.format("dddd")
                color: root.tint
                font.pixelSize: 12
                font.weight: Font.Bold
            }

            Text {
                text: Time.date.getDate()
                color: root.ink
                font.family: root.numerals
                font.pixelSize: 40
                font.weight: Font.Medium
            }
        }

        Ring {
            visible: root.gauged
            width: 54
            height: 54
            thickness: 6
            value: (root.snapshot?.percent ?? 0) / 100
            color: root.tint
        }

        Rectangle {
            visible: root.symbol !== "" && !root.agenda
            x: root.gauged ? 12 : 0
            y: x
            width: 30
            height: 30
            radius: 9
            color: root.gauged ? "transparent" : root.tint

            Symbol {
                anchors.centerIn: parent
                text: root.symbol
                size: root.gauged ? 24 : 20
                color: root.gauged ? root.tint : "#ffffff"
            }
        }

        Image {
            visible: root.symbol === ""
            width: 32
            height: 32
            source: root.info?.iconSource ?? ""
            sourceSize: Qt.size(64, 64)
            fillMode: Image.PreserveAspectFit
            mipmap: true
        }

        Row {
            anchors.right: parent.right
            spacing: 6

            Repeater {
                model: root.actions.slice(0, 2)

                Rectangle {
                    id: action

                    required property var modelData
                    readonly property string icon: [
                        [/new|compose|add|create/, "add"], [/mute/, "volume_off"], [/record/, "mic"],
                        [/power|wifi/, "power_settings_new"], [/sleep/, "bedtime"]
                    ].find(rule => rule[0].test(modelData.id))?.[1] ?? "play_arrow"

                    width: 28
                    height: 28
                    radius: 14
                    color: Qt.alpha(root.tint, actionMouse.containsMouse ? 0.28 : 0.15)

                    Symbol {
                        anchors.centerIn: parent
                        text: action.icon
                        size: 18
                        color: root.tint
                    }

                    MouseArea {
                        id: actionMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.invoked(action.modelData)
                    }
                }
            }
        }

        Text {
            visible: smallRows.visible && !root.agenda
            x: 38
            width: parent.width - x - (root.actions.length ? 34 : 0)
            height: 30
            text: root.headline
            color: root.ink
            font.pixelSize: 13
            font.weight: Font.DemiBold
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
            textFormat: Text.PlainText
        }

        Column {
            visible: !smallRows.visible
            x: root.large && !root.agenda ? (root.gauged ? 68 : 42) : 0
            y: root.large && !root.agenda ? (root.gauged ? 5 : 0) : parent.height - height
            width: parent.width - x - (root.large && !root.agenda ? 70 : 0)
            spacing: 2

            Text {
                width: parent.width
                text: root.large ? root.headline : root.headline.replace(" · ", "\n")
                color: root.ink
                font.family: root.figure ? root.numerals : Qt.application.font.family
                font.pixelSize: root.figure && !root.large ? 32 : 18
                font.weight: Font.DemiBold
                elide: Text.ElideRight
                wrapMode: Text.Wrap
                maximumLineCount: root.large ? 1 : 2
                lineHeight: 1.05
                textFormat: Text.PlainText
            }

            Text {
                visible: text.length > 0
                width: parent.width
                text: root.subline || (root.info?.label ?? "")
                color: root.dim
                font.pixelSize: 12
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }
        }

        Rows {
            id: smallRows

            visible: root.listed && !root.gauged && (root.size === "small" || root.agenda && !root.large)
            anchors.bottom: parent.bottom
            width: parent.width
            limit: 2
        }
    }

    Rows {
        visible: root.large || root.wide && !root.agenda
        x: root.large ? 16 : 176
        y: root.large ? (root.agenda ? 180 : root.gauged ? 88 : 76) : (root.height - height) / 2
        width: root.width - x - 16
        limit: root.large ? (root.agenda ? 4 : 6) : 3
    }

    component Rows: Column {
        id: rows

        property int limit: 2

        spacing: 9

        Repeater {
            model: (root.snapshot?.items ?? []).slice(0, rows.limit)

            Item {
                id: row

                required property var modelData
                required property int index
                readonly property var toggle: modelData.toggle ?? null
                readonly property bool check: toggle?.check ?? false
                readonly property bool on: root.flipped[index] ?? toggle?.on ?? false
                readonly property bool gauged: modelData.percent !== undefined
                readonly property string detail: [WidgetHub.timeText(modelData), modelData.detail].filter(Boolean).join(" · ")

                function flip(): void {
                    if (root.flipped[index] !== undefined)
                        return;
                    root.flipped = Object.assign({}, root.flipped, { [index]: !on });
                    root.invoked({ id: toggle.id, arguments: toggle.arguments });
                }

                width: rows.width
                height: 32

                Rectangle {
                    visible: !row.toggle && !row.modelData.symbol && !row.gauged
                    width: 3
                    height: parent.height
                    radius: 1.5
                    color: root.tint
                }

                Rectangle {
                    visible: Boolean(row.modelData.symbol)
                    y: 2
                    width: 28
                    height: 28
                    radius: 8
                    color: Qt.alpha(root.tint, 0.15)

                    Symbol {
                        anchors.centerIn: parent
                        text: row.modelData.symbol ?? ""
                        size: 18
                        color: root.tint
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: typeof row.modelData.link === "string"
                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                    onClicked: root.opened(row.modelData.link)
                }

                Column {
                    x: row.modelData.symbol ? 37 : row.check ? 30 : row.toggle || row.gauged ? 0 : 11
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - x - (row.toggle && !row.check ? 44 : 0)
                    spacing: row.gauged ? 6 : 1

                    Item {
                        width: parent.width
                        height: title.height

                        Text {
                            id: title

                            width: parent.width - (value.visible ? value.width + 8 : 0)
                            text: row.modelData.title
                            color: row.check && row.on || row.toggle && !row.check && !row.on ? root.dim : root.ink
                            font.pixelSize: 13
                            font.weight: Font.Medium
                            font.strikeout: row.check && row.on
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }

                        Text {
                            id: value

                            visible: row.gauged
                            anchors.right: parent.right
                            anchors.baseline: title.baseline
                            width: Math.min(implicitWidth, parent.width * 0.6)
                            text: row.detail
                            color: root.dim
                            font.pixelSize: 11
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                        }
                    }

                    Text {
                        visible: !row.gauged && row.detail.length > 0
                        width: parent.width
                        text: row.detail
                        color: root.dim
                        font.pixelSize: 11
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Rectangle {
                        visible: row.gauged
                        width: parent.width
                        height: 5
                        radius: 2.5
                        color: Qt.alpha(root.tint, 0.16)

                        Rectangle {
                            width: Math.max(5, parent.width * (row.modelData.percent ?? 0) / 100)
                            height: 5
                            radius: 2.5
                            color: root.tint
                        }
                    }
                }

                Rectangle {
                    visible: row.check
                    y: 6
                    width: 20
                    height: 20
                    radius: 10
                    color: row.on ? root.tint : "transparent"
                    border.width: row.on ? 0 : 2
                    border.color: Qt.alpha(root.dim, 0.6)

                    Symbol {
                        visible: row.on
                        anchors.centerIn: parent
                        text: "check"
                        size: 15
                        color: "#ffffff"
                    }

                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -5
                        cursorShape: Qt.PointingHandCursor
                        onClicked: row.flip()
                    }
                }

                Rectangle {
                    visible: row.toggle !== null && !row.check
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: 36
                    height: 22
                    radius: 11
                    color: row.on ? root.tint : Qt.alpha(root.dim, 0.3)

                    Behavior on color {
                        ColorAnimation {
                            duration: Motion.ms(140)
                        }
                    }

                    Rectangle {
                        x: row.on ? 16 : 2
                        y: 2
                        width: 18
                        height: 18
                        radius: 9
                        color: "#ffffff"

                        Behavior on x {
                            NumberAnimation {
                                duration: Motion.ms(140)
                                easing.type: Easing.OutCubic
                            }
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -5
                        cursorShape: Qt.PointingHandCursor
                        onClicked: row.flip()
                    }
                }
            }
        }
    }
}
