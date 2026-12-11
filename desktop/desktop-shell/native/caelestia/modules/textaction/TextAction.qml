pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia.I18n
import qs.services

// Long right press on selected text: translate or rewrite it next to the cursor.
Scope {
    id: root

    property bool open: false
    property bool busy: false
    property string resultText: ""
    property string errorText: ""
    property string action: "translate"
    property ShellScreen screen: null
    property real pointX: 0
    property real pointY: 0

    readonly property string title: action === "rewrite"
        ? Tr.tr("Rewrite")
        : action === "custom"
            ? Tr.tr("Custom prompt")
            : Tr.tr("Translate to %1").arg(Quiet.longRightPressLanguage)

    function run(x: real, y: real): void {
        action = ["rewrite", "custom"].includes(Quiet.longRightPress) ? Quiet.longRightPress : "translate";
        screen = Screens.screens.find(s => x >= s.x && x < s.x + s.width && y >= s.y && y < s.y + s.height)
            ?? Screens.screens[0] ?? null;
        if (!screen)
            return;
        pointX = x - screen.x;
        pointY = y - screen.y;
        resultText = "";
        errorText = "";
        busy = true;
        open = true;
        proc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/text_action.py"), action,
            action === "custom" ? Quiet.longRightPressPrompt : Quiet.longRightPressLanguage]);
    }

    function close(): void {
        proc.running = false;
        open = false;
        busy = false;
    }

    IpcHandler {
        function run(x: int, y: int): void {
            root.run(x, y);
        }

        target: "textAction"
    }

    Process {
        id: proc

        stdout: StdioCollector {
            onStreamFinished: {
                if (!root.busy)
                    return;
                root.busy = false;
                try {
                    const reply = JSON.parse(text);
                    if (reply.ok)
                        root.resultText = reply.text;
                    else
                        root.errorText = reply.error === "no_selection"
                            ? Tr.tr("Select some text first.")
                            : reply.error === "no_prompt"
                                ? Tr.tr("Add a custom prompt in Settings > Mouse.")
                                : `${reply.error}`;
                } catch (error) {
                    root.errorText = Tr.tr("Couldn't reach Yu OS AI.");
                }
            }
        }
    }

    PanelWindow {
        id: overlay

        readonly property color cardBg: Quiet.light ? "#fcfdff" : "#1a1f2b"
        readonly property color textPrimary: Quiet.light ? "#151c28" : "#eef2f8"
        readonly property color textSecondary: Quiet.light ? "#5b667a" : "#97a3b8"
        readonly property color outerBorder: Quiet.light ? Qt.alpha("#0f2042", 0.14) : Qt.rgba(1, 1, 1, 0.14)

        visible: root.open && root.screen !== null
        screen: root.screen
        color: "transparent"
        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }
        WlrLayershell.namespace: "yuos-text-action"
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.exclusionMode: ExclusionMode.Ignore
        exclusiveZone: 0
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.OnDemand

        MouseArea {
            anchors.fill: parent
            onPressed: root.close()
        }

        Item {
            id: card

            width: 380
            height: Math.min(content.implicitHeight + 32, overlay.height - 32)
            x: Math.max(8, Math.min(overlay.width - width - 8, root.pointX + 12))
            y: root.pointY + 16 + height > overlay.height - 8
                ? Math.max(8, root.pointY - height - 12)
                : root.pointY + 16
            focus: true
            Keys.onEscapePressed: root.close()

            RectangularShadow {
                anchors.fill: frame
                radius: frame.radius
                blur: 32
                spread: -4
                offset.y: 10
                color: Quiet.light ? Qt.alpha("#0a1630", 0.2) : Qt.rgba(0, 0, 0, 0.55)
            }

            ClippingRectangle {
                id: frame

                anchors.fill: parent
                radius: 14
                color: overlay.cardBg
                border.width: 1
                border.color: overlay.outerBorder

                MouseArea {
                    anchors.fill: parent
                }

                ColumnLayout {
                    id: content

                    anchors.fill: parent
                    anchors.margins: 16
                    spacing: 10

                    RowLayout {
                        Layout.fillWidth: true

                        Text {
                            Layout.fillWidth: true
                            text: root.title
                            color: overlay.textSecondary
                            font.pixelSize: 12
                            font.weight: Font.DemiBold
                        }

                        Text {
                            visible: root.resultText.length > 0
                            text: copied.running ? Tr.tr("Copied") : Tr.tr("Copy")
                            color: Quiet.accent
                            font.pixelSize: 12
                            font.weight: Font.DemiBold

                            MouseArea {
                                anchors.fill: parent
                                anchors.margins: -6
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    Quickshell.execDetached(["wl-copy", "--", root.resultText]);
                                    copied.restart();
                                }
                            }

                            Timer {
                                id: copied

                                interval: 1200
                            }
                        }
                    }

                    Flickable {
                        Layout.fillWidth: true
                        Layout.preferredHeight: Math.min(body.implicitHeight, 360)
                        contentHeight: body.implicitHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds

                        TextEdit {
                            id: body

                            width: parent.width
                            readOnly: true
                            selectByMouse: true
                            wrapMode: TextEdit.Wrap
                            text: root.busy ? Tr.tr("Working…") : (root.errorText || root.resultText)
                            color: root.busy || root.errorText ? overlay.textSecondary : overlay.textPrimary
                            font.pixelSize: 14
                        }
                    }
                }
            }
        }
    }
}
