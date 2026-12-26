pragma ComponentBehavior: Bound

import QtQuick
import qs.services

// A dot for every day of the year, day of the month or hour of the day.
Face {
    id: root

    readonly property var progress: WidgetHub.progressStats()
    readonly property int total: progress.total
    readonly property int current: Math.floor(progress.fraction * total)
    readonly property real fieldWidth: width - pad * 2
    readonly property real fieldHeight: height - pad - 44
    readonly property int columns: {
        let best = 1;
        let widest = 0;
        for (let count = 1; count <= total; count++) {
            const pitch = Math.min(fieldWidth / count, fieldHeight / Math.ceil(total / count));
            if (pitch > widest + 0.01) {
                widest = pitch;
                best = count;
            }
        }
        return best;
    }
    readonly property real pitch: Math.min(fieldWidth / columns, fieldHeight / Math.ceil(total / columns))

    Item {
        x: root.pad
        y: root.pad
        width: root.fieldWidth
        height: root.fieldHeight

        Item {
            anchors.centerIn: parent
            width: root.pitch * root.columns
            height: root.pitch * Math.ceil(root.total / root.columns)

            Repeater {
                model: root.total

                Rectangle {
                    required property int index

                    x: (index % root.columns + 0.5) * root.pitch - width / 2
                    y: (Math.floor(index / root.columns) + 0.5) * root.pitch - height / 2
                    width: root.pitch * 0.64
                    height: width
                    radius: width / 2
                    antialiasing: true
                    color: index === root.current ? "#ff5a4f" : index < root.current ? root.ink : Qt.alpha(root.ink, 0.14)
                }
            }
        }
    }

    Text {
        x: root.pad
        anchors.baseline: percent.baseline
        text: root.progress.label
        color: root.dim
        font.pixelSize: 13
        font.weight: Font.Medium
        textFormat: Text.PlainText
    }

    Text {
        id: percent

        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.rightMargin: root.pad
        anchors.bottomMargin: 6
        text: `${root.progress.percent}%`
        color: root.ink
        font.family: root.numerals
        font.pixelSize: 28
        font.weight: Font.DemiBold
        textFormat: Text.PlainText
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: {
            const modes = ["year", "month", "day"];
            Quiet.setDockProgressMode(modes[(modes.indexOf(Quiet.dockProgressMode) + 1) % 3]);
        }
    }
}
