pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.services

// One month at a time; the next one slides in from its side.
ColumnLayout {
    id: root

    // Months since year 0.
    property int month: thisMonth
    readonly property int thisMonth: Time.date.getFullYear() * 12 + Time.date.getMonth()
    readonly property string today: Time.date.toDateString()
    property bool animated: true

    function reset(): void {
        month = thisMonth;
    }

    spacing: 8

    RowLayout {
        Layout.fillWidth: true
        spacing: 2

        Text {
            Layout.fillWidth: true
            Layout.leftMargin: 8
            text: Tr.formatDateTime(new Date(Math.floor(root.month / 12), root.month % 12, 1), Tr.trCtx("MMMM yyyy", "date format"))
            color: Quiet.ink
            font.pixelSize: Math.round(14 * GlobalConfig.appearance.font.scale)
            font.weight: Font.DemiBold
        }

        Repeater {
            model: [-1, 1]

            QuietButton {
                id: arrow

                required property int modelData

                implicitWidth: 28
                implicitHeight: 28
                cornerRadius: 14
                padding: 0
                Accessible.name: modelData < 0 ? Tr.tr("Previous") : Tr.tr("Next")
                onClicked: root.month += modelData

                contentItem: Item {
                    ControlIcon {
                        anchors.centerIn: parent
                        size: 13
                        weight: 1.8
                        drawing: arrow.modelData < 0 ? "M10 3.5 L5.5 8 L10 12.5" : "M6 3.5 L10.5 8 L6 12.5"
                    }
                }
            }
        }
    }

    Item {
        id: days

        readonly property real cellWidth: width / 7
        readonly property real cellHeight: 32

        Layout.fillWidth: true
        implicitHeight: 24 + cellHeight * 6
        clip: true

        Spring {
            id: slide

            target: root.month
            animated: root.animated
            stiffness: 240
            damping: 29
            precision: 0.001
        }

        WheelHandler {
            property real turned: 0

            onWheel: event => {
                turned += event.angleDelta.y;
                if (Math.abs(turned) < 120)
                    return;
                root.month -= Math.sign(turned);
                turned = 0;
            }
        }

        Repeater {
            model: [Tr.trCtx("Su", "weekday"), Tr.trCtx("Mo", "weekday"), Tr.trCtx("Tu", "weekday"), Tr.trCtx("We", "weekday"), Tr.trCtx("Th", "weekday"), Tr.trCtx("Fr", "weekday"), Tr.trCtx("Sa", "weekday")]

            Text {
                required property string modelData
                required property int index

                x: index * days.cellWidth
                width: days.cellWidth
                height: 20
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                text: modelData
                color: Quiet.dim
                font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                font.weight: Font.Medium
            }
        }

        // Two pages take turns: the one on show and the one beside it.
        Repeater {
            model: 2

            Item {
                id: page

                required property int index
                readonly property int base: Math.floor(slide.value)
                readonly property int month: base % 2 === index ? base : base + 1
                readonly property int year: Math.floor(month / 12)
                readonly property int lead: new Date(year, month % 12, 1).getDay()

                x: (month - slide.value) * (days.width + 12)
                y: 24
                width: days.width
                height: days.cellHeight * 6
                visible: Math.abs(x) < days.width + 12

                Repeater {
                    model: 42

                    Item {
                        id: cell

                        required property int index
                        readonly property date day: new Date(page.year, page.month % 12, 1 - page.lead + index)
                        readonly property bool inside: day.getMonth() === page.month % 12
                        readonly property bool today: inside && day.toDateString() === root.today

                        x: index % 7 * days.cellWidth
                        y: Math.floor(index / 7) * days.cellHeight
                        width: days.cellWidth
                        height: days.cellHeight

                        Rectangle {
                            visible: cell.today
                            anchors.centerIn: parent
                            width: 28
                            height: 28
                            radius: 14
                            color: Quiet.accent
                        }

                        Text {
                            anchors.centerIn: parent
                            text: cell.day.getDate()
                            color: cell.today ? "#ffffff" : Quiet.ink
                            opacity: cell.inside ? 1 : 0.26
                            font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                            font.weight: cell.today ? Font.DemiBold : Font.Normal
                        }
                    }
                }
            }
        }
    }
}
