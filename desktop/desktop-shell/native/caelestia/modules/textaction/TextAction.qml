pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

// Long right press on selected text: translate or rewrite it next to the cursor.
Scope {
    id: root

    property bool open: false
    property bool busy: false
    property string resultText: ""
    property string errorText: ""
    property string action: "translate"
    property real pointX: 0
    property real pointY: 0

    function run(x: real, y: real): void {
        action = ["rewrite", "custom"].includes(Quiet.longRightPress) ? Quiet.longRightPress : "translate";
        const screen = Screens.screens.find(s => x >= s.x && x < s.x + s.width && y >= s.y && y < s.y + s.height)
            ?? Screens.screens.find(s => s.name === Quiet.primaryDisplayName);
        if (!screen)
            return;
        overlay.screen = screen;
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

    StyledWindow {
        id: overlay

        // It hangs from the pointer, or stands on it in the lower half of the screen, and
        // grows away from it.
        readonly property bool above: root.pointY > height * 0.6
        readonly property real cardWidth: root.busy ? working.implicitWidth + 28 : Math.min(380, ruler.implicitWidth + 32)
        readonly property real cardHeight: root.busy ? working.implicitHeight + 20 : Math.min(body.implicitHeight, 360) + 28
        property real reveal: root.open ? 1 : 0

        name: "yuos-text-action"
        visible: root.open || reveal > 0
        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.exclusionMode: ExclusionMode.Ignore
        WlrLayershell.keyboardFocus: root.open ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

        BackgroundEffect.blurRegion: Region {
            x: Math.round(card.x)
            y: Math.round(card.y)
            width: overlay.reveal > 0.08 ? Math.round(card.width) : 0
            height: overlay.reveal > 0.08 ? Math.round(card.height) : 0
            radius: Math.round(card.radius)
        }

        mask: Region {
            width: root.open ? overlay.width : 0
            height: root.open ? overlay.height : 0
        }

        Behavior on reveal {
            NumberAnimation {
                duration: Motion.ms(120)
                easing.type: Easing.OutCubic
            }
        }

        Spring {
            id: wide

            target: overlay.cardWidth
            stiffness: 340
            damping: 32
            animated: root.open && overlay.reveal > 0
        }

        Spring {
            id: tall

            target: overlay.cardHeight
            stiffness: 340
            damping: 32
            animated: root.open && overlay.reveal > 0
        }

        MouseArea {
            anchors.fill: parent
            onPressed: root.close()
        }

        Glass {
            id: card

            x: Math.round(Math.max(8, Math.min(overlay.width - 388, root.pointX + 12)))
            y: Math.round(overlay.above ? Math.max(8, root.pointY - 14 - height) : root.pointY + 16)
            width: wide.value
            height: tall.value
            radius: Math.min(height / 2, 18)
            lift: 0.7
            opacity: overlay.reveal
            focus: true
            Keys.onEscapePressed: root.close()

            MouseArea {
                anchors.fill: parent
            }

            RowLayout {
                id: working

                x: 14
                y: 10
                spacing: 9
                opacity: root.busy ? 1 : 0
                visible: opacity > 0

                Behavior on opacity {
                    NumberAnimation {
                        duration: Motion.ms(90)
                    }
                }

                ProgressRing {
                    implicitWidth: 15
                    implicitHeight: 15
                    thickness: 2
                }

                Text {
                    text: Tr.tr("Working…")
                    textFormat: Text.PlainText
                    color: Quiet.dim
                    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                }
            }

            // How wide the answer is in one line.
            Text {
                id: ruler

                visible: false
                text: body.text
                font: body.font
            }

            Item {
                anchors.fill: parent
                clip: wide.running || tall.running
                opacity: root.busy ? 0 : 1

                Behavior on opacity {
                    SequentialAnimation {
                        PauseAnimation {
                            duration: Motion.ms(root.busy ? 0 : 70)
                        }
                        NumberAnimation {
                            duration: Motion.ms(170)
                        }
                    }
                }

                Flickable {
                    x: 16
                    y: 14
                    width: overlay.cardWidth - 32
                    height: overlay.cardHeight - 28
                    contentHeight: body.implicitHeight
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds

                    TextEdit {
                        id: body

                        width: 348
                        readOnly: true
                        selectByMouse: true
                        wrapMode: TextEdit.Wrap
                        text: root.errorText || root.resultText
                        textFormat: TextEdit.PlainText
                        color: root.errorText ? Quiet.dim : Quiet.ink
                        selectionColor: Quiet.accent
                        selectedTextColor: "#ffffff"
                        font.pixelSize: Math.round(14 * GlobalConfig.appearance.font.scale)
                    }
                }
            }
        }
    }
}
