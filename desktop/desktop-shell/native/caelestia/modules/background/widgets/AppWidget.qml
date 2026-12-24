pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.I18n
import qs.services

// Any App's widget: its snapshot drawn as a badge, a headline and a short list.
Face {
    id: root

    property var snapshot: null
    property string error: ""

    readonly property string key: info?.key ?? ""
    readonly property bool large: size === "large"
    readonly property bool agenda: key === "calendar:today"
    // Settings widgets share one App icon, so each gets its own badge.
    readonly property var badge: ({
        "yuos-settings:sound": ["volume_up", "#ff5fa2"],
        "yuos-settings:devices": ["bluetooth", "#0a84ff"],
        "yuos-settings:status": ["wifi", "#0a84ff"],
        "yuos-settings:battery": ["battery_full", "#2fbf71"],
        "hardware-center:status": ["monitor_heart", "#ff5a4f"],
        "storage-manager:volumes": ["hard_drive_2", "#8b7bff"],
        "calendar:today": ["calendar_today", "#ff453a"],
        "calendar:tasks": ["check_circle", "#ff9f0a"]
    })[key] ?? null
    readonly property color tint: badge?.[1] ?? (Quiet.light ? Quiet.accent : "#5b9bff")
    readonly property string headline: snapshot
        ? WidgetHub.headlineFor(info?.label ?? "", snapshot, info?.appName ?? "")
        : error ? Tr.tr("Unavailable") : Tr.tr("Loading...")
    readonly property string subline: snapshot ? WidgetHub.sublineFor(info?.label ?? "", snapshot) : error
    readonly property var percent: /^(\d{1,3})\s*%$/.exec(headline)
    readonly property bool listed: (snapshot?.items?.length ?? 0) > 0
    readonly property var actions: (snapshot?.actions ?? []).map(action => ({
        action,
        declared: info?.actions?.find(item => item.id === action.id)
    })).filter(item => item.declared)

    signal opened(string uri)
    signal invoked(var action)

    // With nothing to list, a wide card shows the month or a faint picture instead.
    Loader {
        active: root.wide && !root.listed && root.snapshot !== null
        anchors.right: parent.right
        anchors.rightMargin: root.agenda ? 18 : 22
        anchors.verticalCenter: parent.verticalCenter
        sourceComponent: root.agenda ? month : watermark
    }

    Component {
        id: month

        Grid {
            readonly property date first: new Date(Time.date.getFullYear(), Time.date.getMonth(), 1)
            readonly property int lead: (first.getDay() - Tr.locale.firstDayOfWeek + 7) % 7
            readonly property int days: new Date(Time.date.getFullYear(), Time.date.getMonth() + 1, 0).getDate()

            columns: 7

            Repeater {
                model: parent.lead + parent.days

                Rectangle {
                    required property int index
                    readonly property int day: index - parent.lead + 1
                    readonly property bool today: day === Time.date.getDate()

                    width: 24
                    height: 24
                    radius: 12
                    color: today ? root.tint : "transparent"

                    Text {
                        visible: parent.day > 0
                        anchors.centerIn: parent
                        text: parent.day
                        color: parent.today ? "#ffffff" : parent.day < Time.date.getDate() ? Qt.alpha(root.dim, 0.6) : root.ink
                        font.pixelSize: 12
                        font.weight: parent.today ? Font.Bold : Font.Medium
                    }
                }
            }
        }
    }

    Component {
        id: watermark

        Item {
            width: 96
            height: 96

            Symbol {
                visible: root.badge !== null
                anchors.centerIn: parent
                text: root.badge?.[0] ?? ""
                size: 96
                color: Qt.alpha(root.tint, 0.16)
            }

            Image {
                visible: root.badge === null
                anchors.fill: parent
                source: root.info?.iconSource ?? ""
                sourceSize: Qt.size(192, 192)
                opacity: 0.32
            }
        }
    }

    Item {
        id: lead

        x: 16
        y: 16
        width: root.large || root.wide && !root.listed ? root.width - 32 : 140
        height: root.large ? 46 : root.height - 32

        // Today's date stands in for the calendar's icon.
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
                font.pixelSize: root.large ? 32 : 40
                font.weight: Font.Medium
            }
        }

        Ring {
            visible: root.percent !== null
            width: 54
            height: 54
            thickness: 6
            value: root.percent ? Number(root.percent[1]) / 100 : 0
            color: root.tint
        }

        Rectangle {
            visible: root.badge !== null && !root.agenda
            x: root.percent ? 12 : 0
            y: x
            width: 30
            height: 30
            radius: root.percent ? 15 : 9
            color: root.percent ? "transparent" : root.tint

            Symbol {
                anchors.centerIn: parent
                text: root.badge?.[0] ?? ""
                size: root.percent ? 24 : 20
                color: root.percent ? root.tint : "#ffffff"
            }
        }

        Image {
            visible: root.badge === null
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
                        [/new|compose|add|create/, "add"], [/mute/, "volume_off"], [/power|wifi|toggle/, "power_settings_new"], [/sleep/, "bedtime"]
                    ].find(rule => rule[0].test(modelData.action.id))?.[1] ?? ""

                    width: icon ? 28 : Math.min(76, caption.implicitWidth + 18)
                    height: 28
                    radius: 14
                    color: Qt.alpha(root.tint, actionMouse.containsMouse ? 0.26 : 0.14)

                    Symbol {
                        anchors.centerIn: parent
                        text: action.icon
                        size: 18
                        color: root.tint
                    }

                    Text {
                        id: caption

                        visible: !action.icon
                        anchors.fill: parent
                        anchors.leftMargin: 9
                        anchors.rightMargin: 9
                        text: WidgetHub.localizedText(action.modelData.declared.label, action.modelData.action.id)
                        color: root.tint
                        font.pixelSize: 11
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        textFormat: Text.PlainText
                    }

                    MouseArea {
                        id: actionMouse

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.invoked(action.modelData.action)
                    }
                }
            }
        }

        // The small card has room for the headline or the list, whichever says more.
        Column {
            visible: !(root.size === "small" && smallRows.visible)
            x: root.large ? (root.agenda ? 90 : 44) : 0
            y: root.large ? 0 : parent.height - height
            width: parent.width - x - (root.large ? 70 : 0)
            spacing: 2

            Text {
                width: parent.width
                text: root.large ? root.headline : root.headline.replace(" · ", "\n")
                color: root.ink
                font.family: root.percent ? root.numerals : Qt.application.font.family
                font.pixelSize: root.percent ? 32 : 18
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
                text: root.percent ? root.snapshot?.items?.[0]?.detail ?? "" : root.subline || (root.info?.label ?? "")
                color: root.dim
                font.pixelSize: 12
                elide: Text.ElideRight
                textFormat: Text.PlainText
            }
        }

        Rows {
            id: smallRows

            visible: root.size === "small" && !root.percent && root.listed
            anchors.bottom: parent.bottom
            width: parent.width
            limit: 2
        }
    }

    Rows {
        visible: root.wide
        x: root.large ? 16 : 176
        y: root.large ? 74 : (root.height - height) / 2
        width: root.width - x - 16
        limit: root.large ? 6 : 3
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

                width: rows.width
                height: 32

                Rectangle {
                    width: 3
                    height: parent.height
                    radius: 1.5
                    color: root.tint
                }

                Column {
                    x: 11
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - x
                    spacing: 1

                    Text {
                        width: parent.width
                        text: row.modelData.title ?? ""
                        color: root.ink
                        font.pixelSize: 13
                        font.weight: Font.Medium
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    Text {
                        visible: text.length > 0
                        width: parent.width
                        text: row.modelData.detail ?? ""
                        color: root.dim
                        font.pixelSize: 11
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: typeof row.modelData.link === "string"
                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                    onClicked: root.opened(row.modelData.link)
                }
            }
        }
    }
}
