pragma ComponentBehavior: Bound

import QtQuick
import Caelestia.Config
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia
import Caelestia.I18n
import qs.components.containers
import qs.components.misc
import qs.services

Scope {
    id: root

    property bool capturing: false
    property bool active: false
    property string sessionDir: ""
    property var snapshots: ({})
    property string dragScreen: ""
    property bool dragging: false
    property real startX: 0
    property real startY: 0
    property real curX: 0
    property real curY: 0

    readonly property string helperScript: Quickshell.shellPath("utils/scripts/screenshot_freeze.py")

    function start(): void {
        if (capturing || active || cropProc.running)
            return;
        const runtimeDir = Quickshell.env("XDG_RUNTIME_DIR") || "/tmp";
        sessionDir = `${runtimeDir}/yuos-shot-${Date.now()}`;
        const screenNames = [];
        for (const s of Screens.screens) {
            if (s && s.name)
                screenNames.push(s.name);
        }
        capturing = true;
        freezeProc.command = ["/usr/bin/python3", helperScript, "freeze", sessionDir, ...screenNames];
        freezeProc.running = true;
    }

    function cancel(): void {
        const dir = sessionDir;
        active = false;
        capturing = false;
        dragging = false;
        dragScreen = "";
        snapshots = ({});
        sessionDir = "";
        if (dir)
            Quickshell.execDetached(["/usr/bin/python3", helperScript, "cleanup", dir]);
    }

    function commit(screenName: string, x: real, y: real, w: real, h: real, logicalW: real, logicalH: real): void {
        const src = snapshots[screenName] ?? snapshots[""] ?? "";
        const dir = sessionDir;
        active = false;
        dragging = false;
        dragScreen = "";
        snapshots = ({});
        sessionDir = "";
        if (!src) {
            if (dir)
                Quickshell.execDetached(["/usr/bin/python3", helperScript, "cleanup", dir]);
            return;
        }
        cropProc.command = [
            "/usr/bin/python3", helperScript, "crop",
            src, dir,
            String(x), String(y), String(w), String(h),
            String(logicalW), String(logicalH)
        ];
        cropProc.running = true;
    }

    CustomShortcut {
        name: "screenshot"
        description: "Open Capture"
        onPressed: root.start()
    }

    Connections {
        target: ShellState
        function onScreenshotRequested(): void {
            root.start();
        }
    }

    IpcHandler {
        target: "screenshot"

        function capture(): void {
            root.start();
        }

        function cancel(): void {
            root.cancel();
        }
    }

    Process {
        id: freezeProc

        stdout: StdioCollector { id: freezeOut }
        stderr: StdioCollector { id: freezeErr }
        onExited: exitCode => {
            root.capturing = false;
            if (exitCode !== 0) {
                root.sessionDir = "";
                const msg = freezeErr.text.trim();
                Toaster.toast(Tr.tr("Screenshot failed"), msg || Tr.tr("Could not capture screen."), "error", Toast.Error);
                return;
            }
            try {
                const parsed = JSON.parse(freezeOut.text);
                if (parsed && typeof parsed === "object") {
                    root.snapshots = parsed;
                    root.dragging = false;
                    root.dragScreen = "";
                    root.active = true;
                    return;
                }
            } catch (error) {}
            root.cancel();
        }
    }

    Process {
        id: cropProc

        stdout: StdioCollector { id: cropOut }
        stderr: StdioCollector { id: cropErr }
        onExited: exitCode => {
            if (exitCode !== 0) {
                const msg = cropErr.text.trim();
                Toaster.toast(Tr.tr("Screenshot failed"), msg || Tr.tr("Could not save screenshot."), "error", Toast.Error);
                return;
            }
            const saved = cropOut.text.trim();
            if (saved) {
                Sounds.play("screenshot");
                Toaster.toast(Tr.tr("Screenshot saved"), saved, "photo_camera", Toast.Success);
            }
        }
    }

    Variants {
        model: root.active ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData
            readonly property string snapshotPath: root.snapshots[modelData.name] ?? root.snapshots[""] ?? ""
            readonly property bool selectingHere: root.dragging && root.dragScreen === modelData.name
            readonly property real selX: Math.min(root.startX, root.curX)
            readonly property real selY: Math.min(root.startY, root.curY)
            readonly property real selW: Math.abs(root.curX - root.startX)
            readonly property real selH: Math.abs(root.curY - root.startY)
            readonly property bool hasRect: selectingHere && selW >= 4 && selH >= 4
            readonly property real pixelScaleX: frozenBg.sourceSize.width > 0 && width > 0
                ? frozenBg.sourceSize.width / width : 1
            readonly property real pixelScaleY: frozenBg.sourceSize.height > 0 && height > 0
                ? frozenBg.sourceSize.height / height : 1

            screen: modelData
            name: "yuos-area-picker"
            visible: snapshotPath !== ""
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

            Item {
                id: keyRoot
                anchors.fill: parent
                focus: true

                Component.onCompleted: forceActiveFocus()

                Keys.onEscapePressed: root.cancel()
                Keys.onReturnPressed: root.commit(overlay.modelData.name, 0, 0, 0, 0, overlay.width, overlay.height)
                Keys.onEnterPressed: root.commit(overlay.modelData.name, 0, 0, 0, 0, overlay.width, overlay.height)
                Keys.onSpacePressed: root.commit(overlay.modelData.name, 0, 0, 0, 0, overlay.width, overlay.height)

                Image {
                    id: frozenBg
                    anchors.fill: parent
                    source: overlay.snapshotPath ? `file://${overlay.snapshotPath}` : ""
                    cache: false
                    asynchronous: false
                    smooth: false
                    fillMode: Image.Stretch
                }

                Rectangle {
                    anchors.fill: parent
                    visible: !overlay.hasRect
                    color: "#000000"
                    opacity: 0.25
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: 0
                    y: 0
                    width: parent.width
                    height: Math.max(0, overlay.selY)
                    color: "#000000"
                    opacity: 0.38
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: 0
                    y: overlay.selY + overlay.selH
                    width: parent.width
                    height: Math.max(0, parent.height - (overlay.selY + overlay.selH))
                    color: "#000000"
                    opacity: 0.38
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: 0
                    y: overlay.selY
                    width: Math.max(0, overlay.selX)
                    height: overlay.selH
                    color: "#000000"
                    opacity: 0.38
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: overlay.selX + overlay.selW
                    y: overlay.selY
                    width: Math.max(0, parent.width - (overlay.selX + overlay.selW))
                    height: overlay.selH
                    color: "#000000"
                    opacity: 0.38
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: overlay.selX
                    y: overlay.selY
                    width: overlay.selW
                    height: overlay.selH
                    color: "transparent"
                    border.width: 1.5
                    border.color: Quiet.accent
                }

                Rectangle {
                    visible: overlay.hasRect
                    x: Math.max(6, Math.min(parent.width - width - 6, overlay.selX))
                    y: overlay.selY >= height + 8 ? overlay.selY - height - 6 : overlay.selY + 6
                    width: sizeText.implicitWidth + 14
                    height: sizeText.implicitHeight + 6
                    radius: 5
                    color: Quiet.panel
                    border.width: 1
                    border.color: Quiet.floatingLine

                    Text {
                        id: sizeText
                        anchors.centerIn: parent
                        text: `${Math.max(1, Math.round(overlay.selW * overlay.pixelScaleX))} \u00d7 ${Math.max(1, Math.round(overlay.selH * overlay.pixelScaleY))}`
                        color: Quiet.ink
                        font.pixelSize: Math.round(11 * GlobalConfig.appearance.font.scale)
                        font.weight: Font.Medium
                        textFormat: Text.PlainText
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    cursorShape: Qt.CrossCursor

                    onPressed: mouse => {
                        if (mouse.button === Qt.RightButton) {
                            root.cancel();
                            return;
                        }
                        root.dragScreen = overlay.modelData.name;
                        root.startX = mouse.x;
                        root.startY = mouse.y;
                        root.curX = mouse.x;
                        root.curY = mouse.y;
                        root.dragging = true;
                    }

                    onPositionChanged: mouse => {
                        if (!root.dragging || root.dragScreen !== overlay.modelData.name)
                            return;
                        root.curX = Math.max(0, Math.min(overlay.width, mouse.x));
                        root.curY = Math.max(0, Math.min(overlay.height, mouse.y));
                    }

                    onReleased: mouse => {
                        if (mouse.button !== Qt.LeftButton || !root.dragging || root.dragScreen !== overlay.modelData.name)
                            return;
                        const x = overlay.selX;
                        const y = overlay.selY;
                        const w = overlay.selW;
                        const h = overlay.selH;
                        if (w >= 4 && h >= 4) {
                            root.commit(overlay.modelData.name, x, y, w, h, overlay.width, overlay.height);
                        } else {
                            root.dragging = false;
                            root.dragScreen = "";
                        }
                    }
                }
            }
        }
    }
}
