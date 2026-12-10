pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia
import Caelestia.I18n
import Caelestia.State
import qs.services

Item {
    id: root

    required property var screen
    property bool editing: false
    property bool galleryVisible: false

    readonly property string screenName: screen?.name ?? ""
    readonly property real widgetWidth: Math.max(1, Math.min(236, width - 24))
    readonly property var savedWidgets: {
        const values = Quiet.widgetLayouts[screenName];
        return Array.isArray(values) ? values : [];
    }
    readonly property var widgets: savedWidgets.filter(widget =>
        widget
        && typeof widget.id === "string"
        && (widget.kind === "clock" || widget.kind === "media")
    ).slice(0, 12)

    function addWidget(kind: string): void {
        if (kind !== "clock" && kind !== "media")
            return;
        if (savedWidgets.length >= 12) {
            Toaster.toast(Tr.tr("Widget limit reached"), Tr.tr("Remove a widget before adding another."), "error");
            return;
        }

        let sequence = Date.now();
        let id = `${kind}-${sequence.toString(36)}`;
        while (widgets.some(widget => widget.id === id)) {
            sequence++;
            id = `${kind}-${sequence.toString(36)}`;
        }

        const column = widgets.length % 3;
        const row = Math.floor(widgets.length / 3);
        const x = Math.max(12, Math.min(width - widgetWidth - 12, 24 + column * (widgetWidth + 12)));
        const y = Math.max(72, 84 + row * 172);
        Quiet.saveWidgetLayout(screenName, [...savedWidgets, { id, kind, x, y }]);
    }

    function removeWidget(id: string): void {
        Quiet.saveWidgetLayout(screenName, savedWidgets.filter(widget => widget?.id !== id));
    }

    function moveWidget(id: string, x: real, y: real): void {
        const moved = savedWidgets.map(widget => widget?.id === id
            ? {
                ...widget,
                x: Math.max(12, Math.min(width - widgetWidth - 12, Math.round(x))),
                y: Math.max(72, Math.min(height - 144, Math.round(y)))
            }
            : widget);
        Quiet.saveWidgetLayout(screenName, moved);
    }

    focus: galleryVisible
    Keys.onEscapePressed: galleryVisible = false

    Repeater {
        model: root.widgets

        delegate: Rectangle {
            id: widgetCard

            required property var modelData
            readonly property real savedX: Math.max(12, Math.min(root.width - width - 12, Number(modelData.x) || 24))
            readonly property real savedY: Math.max(72, Math.min(root.height - height - 12, Number(modelData.y) || 84))

            x: savedX
            y: savedY
            width: root.widgetWidth
            height: modelData.kind === "clock" ? 132 : 152
            radius: 18
            color: Quiet.panel
            border.width: root.editing ? 2 : 1
            border.color: root.editing ? Quiet.accent : Quiet.floatingLine
            z: drag.active ? 10 : 1

            DragHandler {
                id: drag

                target: widgetCard
                enabled: root.editing
                onActiveChanged: {
                    if (!active)
                        root.moveWidget(widgetCard.modelData.id, widgetCard.x, widgetCard.y);
                }
            }

            Binding {
                target: widgetCard
                property: "x"
                value: widgetCard.savedX
                when: !drag.active
            }

            Binding {
                target: widgetCard
                property: "y"
                value: widgetCard.savedY
                when: !drag.active
            }

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 16
                spacing: 4

                Text {
                    Layout.fillWidth: true
                    text: widgetCard.modelData.kind === "clock" ? Tr.tr("Clock") : Tr.tr("Now Playing")
                    color: Quiet.dim
                    font.pixelSize: 12
                    elide: Text.ElideRight
                }

                Text {
                    Layout.fillWidth: true
                    text: widgetCard.modelData.kind === "clock"
                        ? `${Time.hourStr}:${Time.minuteStr}`
                        : (Players.active?.metadata["xesam:title"] || Tr.tr("Nothing playing"))
                    color: Quiet.ink
                    font.pixelSize: widgetCard.modelData.kind === "clock" ? 34 : 19
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                }

                Text {
                    Layout.fillWidth: true
                    visible: widgetCard.modelData.kind === "clock" || !!Players.active
                    text: widgetCard.modelData.kind === "clock"
                        ? Time.format("dddd, MMMM d")
                        : (Players.active?.metadata["xesam:artist"] || "")
                    color: Quiet.dim
                    font.pixelSize: 13
                    elide: Text.ElideRight
                }

                RowLayout {
                    visible: widgetCard.modelData.kind === "media" && !!Players.active
                    spacing: 8
                    Layout.fillWidth: true

                    Repeater {
                        model: 3

                        delegate: Rectangle {
                            required property int index

                            Layout.fillWidth: true
                            implicitHeight: 28
                            radius: 8
                            color: Quiet.selected

                            Text {
                                anchors.centerIn: parent
                                text: index === 0
                                    ? Tr.tr("Previous")
                                    : index === 1
                                        ? (Players.active?.isPlaying ? Tr.tr("Pause") : Tr.tr("Play"))
                                        : Tr.tr("Next")
                                color: Quiet.ink
                                font.pixelSize: 11
                            }

                            MouseArea {
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    if (index === 0)
                                        Players.previous();
                                    else if (index === 1)
                                        Players.playPause();
                                    else
                                        Players.next();
                                }
                            }
                        }
                    }
                }
            }

            Rectangle {
                visible: root.editing
                anchors.top: parent.top
                anchors.right: parent.right
                anchors.margins: 6
                width: 24
                height: 24
                radius: 12
                color: Quiet.pressed

                Text {
                    anchors.centerIn: parent
                    text: "×"
                    color: Quiet.ink
                    font.pixelSize: 18
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.removeWidget(widgetCard.modelData.id)
                }
            }
        }
    }

    Rectangle {
        id: gallery

        visible: root.galleryVisible
        z: 20
        width: Math.max(1, Math.min(520, root.width - 32))
        height: 198
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 24
        radius: 20
        color: Quiet.panel
        border.width: 1
        border.color: Quiet.floatingLine

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 16
            spacing: 12

            RowLayout {
                Layout.fillWidth: true

                Text {
                    Layout.fillWidth: true
                    text: Tr.tr("Add Widgets")
                    color: Quiet.ink
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                }

                Text {
                    text: Tr.tr("Close")
                    color: Quiet.dim
                    font.pixelSize: 12

                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -8
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.galleryVisible = false
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 10

                Repeater {
                    model: [
                        { kind: "clock", title: Tr.tr("Clock"), detail: Tr.tr("Time and date") },
                        { kind: "media", title: Tr.tr("Now Playing"), detail: Tr.tr("Control active media") }
                    ]

                    delegate: Rectangle {
                        required property var modelData

                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        radius: 14
                        color: Quiet.field
                        border.width: 1
                        border.color: Quiet.line

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 14
                            spacing: 6

                            Text {
                                text: modelData.title
                                color: Quiet.ink
                                font.pixelSize: 14
                                font.weight: Font.Medium
                            }

                            Text {
                                Layout.fillHeight: true
                                text: modelData.detail
                                color: Quiet.dim
                                font.pixelSize: 12
                            }

                            Text {
                                text: Tr.tr("Add")
                                color: Quiet.accent
                                font.pixelSize: 12
                                font.weight: Font.DemiBold
                            }
                        }

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                root.addWidget(modelData.kind);
                                root.galleryVisible = false;
                                root.editing = true;
                            }
                        }
                    }
                }
            }
        }
    }
}
