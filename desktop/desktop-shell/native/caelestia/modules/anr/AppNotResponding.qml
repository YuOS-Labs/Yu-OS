pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components.containers
import qs.services

Scope {
    id: root

    property var queue: []
    readonly property var current: queue.length > 0 ? queue[0] : null
    readonly property bool active: current !== null
    readonly property bool isZh: {
        const loc = `${Qt.locale().name || Quickshell.env("LANG") || ""}`.toLowerCase();
        return loc.startsWith("zh");
    }

    readonly property var targetScreen: {
        for (const s of Screens.screens)
            if (Hypr.monitorFor(s)?.focused)
                return s;
        return Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    function displayNameFor(appClass: string, appTitle: string): string {
        if (appClass) {
            const norm = Quiet.dockId(appClass) || appClass;
            const resolved = Quiet.title(norm);
            if (resolved && resolved !== norm)
                return resolved;
        }
        if (appTitle)
            return appTitle;
        if (appClass)
            return appClass;
        return isZh ? "应用程序" : Tr.tr("Application");
    }

    function dropSocket(conn: var): void {
        const next = [];
        for (let i = 0; i < queue.length; ++i) {
            if (queue[i].conn !== conn)
                next.push(queue[i]);
        }
        if (next.length !== queue.length)
            queue = next;
    }

    function respond(choice: string): void {
        if (!current)
            return;
        const item = current;
        queue = queue.slice(1);
        try {
            if (item.conn && item.conn.connected) {
                item.conn.write(JSON.stringify({ choice }) + "\n");
                item.conn.flush();
            }
        } catch (err) {}
    }

    function handleMessage(line: string, conn: var): void {
        const trimmed = (line || "").trim();
        if (!trimmed)
            return;
        let msg = null;
        try {
            msg = JSON.parse(trimmed);
        } catch (err) {
            return;
        }
        if (!msg || typeof msg !== "object")
            return;

        if (msg.event === "memory_kill") {
            const procName = `${msg.name || "process"}`;
            const mib = Number(msg.freed_mib) || 0;
            const sizeLabel = mib >= 1024
                ? `${(mib / 1024).toFixed(1)} GB`
                : `${Math.round(mib)} MB`;
            const title = root.isZh
                ? `已强制终止 ${procName}`
                : Tr.tr("Force-quit %1").arg(procName);
            const body = root.isZh
                ? `内存占用过高，已释放 ${sizeLabel}`
                : Tr.tr("Exceeded memory safety limit · freed %1").arg(sizeLabel);
            Toaster.toast(title, body, "memory", Toast.Warning);
            return;
        }

        if (msg.event === "anr_open") {
            const pid = Number(msg.pid) || 0;
            const appClass = `${msg.app_class || ""}`.trim();
            const appTitle = `${msg.app_title || ""}`.trim();
            const filtered = queue.filter(item => !(pid > 0 && item.pid === pid));
            filtered.push({
                conn,
                pid,
                appClass,
                appTitle,
                label: displayNameFor(appClass, appTitle)
            });
            queue = filtered;
        }
    }

    SocketServer {
        id: server

        active: true
        path: `${Quickshell.env("XDG_RUNTIME_DIR") || "/tmp"}/yuos-anr-dialog.sock`
        handler: Socket {
            id: conn

            onConnectedChanged: {
                if (!connected)
                    root.dropSocket(conn);
            }
            parser: SplitParser {
                onRead: line => root.handleMessage(line, conn)
            }
        }
    }

    Variants {
        model: root.active && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isLight: Quiet.light
            readonly property real fontScale: GlobalConfig.appearance.font.scale
            readonly property string fontFamily: "Inter"
            readonly property color ink: isLight ? "#1d1d1f" : "#f5f5f7"
            readonly property color glassTop: isLight
                ? Qt.rgba(0.980, 0.982, 0.990, 0.88)
                : Qt.rgba(0.205, 0.208, 0.226, 0.88)
            readonly property color glassBottom: isLight
                ? Qt.rgba(0.942, 0.946, 0.958, 0.84)
                : Qt.rgba(0.152, 0.155, 0.170, 0.84)
            readonly property color outerBorder: isLight
                ? Qt.rgba(0, 0, 0, 0.10)
                : Qt.rgba(1, 1, 1, 0.16)
            readonly property color innerRim: isLight
                ? Qt.rgba(1, 1, 1, 0.72)
                : Qt.rgba(1, 1, 1, 0.08)

            property real reveal: 0

            screen: modelData
            name: "yuos-anr"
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

            BackgroundEffect.blurRegion: Region {
                item: overlay.reveal > 0.05 ? frame : null
                radius: frame.radius
            }

            mask: Region {
                item: card
                radius: frame.radius
            }

            Component.onCompleted: {
                reveal = 1;
                keyFocusItem.forceActiveFocus();
            }

            Behavior on reveal {
                NumberAnimation {
                    duration: 140
                    easing.type: Easing.OutCubic
                }
            }

            Item {
                id: keyFocusItem

                focus: true
                Keys.onReturnPressed: root.respond("terminate")
                Keys.onEnterPressed: root.respond("terminate")
                Keys.onEscapePressed: root.respond("wait")
            }

            Item {
                id: card

                width: Math.round(268 * overlay.fontScale)
                height: content.implicitHeight + 38
                anchors.centerIn: parent
                opacity: overlay.reveal
                scale: 0.96 + 0.04 * overlay.reveal

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 42
                    spread: -2
                    offset: Qt.vector2d(0, 16)
                    color: Qt.rgba(0, 0, 0, overlay.isLight ? 0.18 : 0.52)
                }

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 8
                    spread: 0
                    offset: Qt.vector2d(0, 2)
                    color: Qt.rgba(0, 0, 0, overlay.isLight ? 0.08 : 0.28)
                }

                ClippingRectangle {
                    id: frame

                    anchors.fill: parent
                    radius: 20
                    color: "transparent"
                    border.width: 1
                    border.color: overlay.outerBorder

                    Rectangle {
                        anchors.fill: parent
                        radius: frame.radius
                        gradient: Gradient {
                            GradientStop { position: 0; color: overlay.glassTop }
                            GradientStop { position: 1; color: overlay.glassBottom }
                        }
                    }

                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: 1
                        radius: frame.radius - 1
                        color: "transparent"
                        border.width: 1
                        border.color: overlay.innerRim
                    }

                    ColumnLayout {
                        id: content

                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.leftMargin: 20
                        anchors.rightMargin: 20
                        anchors.topMargin: 20
                        spacing: 0

                        Item {
                            Layout.alignment: Qt.AlignHCenter
                            implicitWidth: 56
                            implicitHeight: 56

                            Image {
                                anchors.centerIn: parent
                                width: 52
                                height: 52
                                source: Quiet.appIcon(root.current?.appClass ?? "", root.current?.appTitle ?? "")
                                sourceSize: Qt.size(128, 128)
                                fillMode: Image.PreserveAspectFit
                                smooth: true
                                mipmap: true
                            }

                            Rectangle {
                                width: 20
                                height: 20
                                radius: 10
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                color: "#FF3B30"
                                border.width: 1.5
                                border.color: overlay.isLight ? "#ffffff" : "#1c1c1e"

                                Text {
                                    anchors.centerIn: parent
                                    text: "!"
                                    color: "white"
                                    font.family: overlay.fontFamily
                                    font.pixelSize: 12
                                    font.weight: Font.Bold
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 12
                            text: root.isZh
                                ? `“${root.current?.label ?? ""}”未响应`
                                : Tr.tr("“%1” is not responding").arg(root.current?.label ?? "")
                            color: overlay.ink
                            font.family: overlay.fontFamily
                            font.pixelSize: Math.round(14 * overlay.fontScale)
                            font.weight: Font.DemiBold
                            font.letterSpacing: -0.1
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.WordWrap
                            maximumLineCount: 2
                            elide: Text.ElideRight
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.topMargin: 16
                            spacing: 6

                            Rectangle {
                                id: forceQuitBtn

                                Layout.fillWidth: true
                                implicitHeight: 30
                                radius: 7.5
                                border.width: 1
                                border.color: Qt.rgba(0, 0, 0, 0.10)
                                gradient: Gradient {
                                    GradientStop {
                                        position: 0
                                        color: forceQuitArea.pressed ? "#D7261E" : (forceQuitArea.containsMouse ? "#FF5449" : "#FF3B30")
                                    }
                                    GradientStop {
                                        position: 1
                                        color: forceQuitArea.pressed ? "#B81D15" : (forceQuitArea.containsMouse ? "#E8352B" : "#E0281E")
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    anchors.margins: 1
                                    radius: parent.radius - 1
                                    color: "transparent"
                                    border.width: 1
                                    border.color: Qt.rgba(1, 1, 1, 0.22)
                                }

                                Text {
                                    anchors.centerIn: parent
                                    text: root.isZh ? "强制退出" : Tr.tr("Force Quit")
                                    color: "white"
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13 * overlay.fontScale)
                                    font.weight: Font.Medium
                                }

                                MouseArea {
                                    id: forceQuitArea

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: root.respond("terminate")
                                }
                            }

                            Rectangle {
                                id: waitBtn

                                Layout.fillWidth: true
                                implicitHeight: 30
                                radius: 7.5
                                color: overlay.isLight
                                    ? Qt.rgba(0, 0, 0, waitArea.pressed ? 0.11 : (waitArea.containsMouse ? 0.075 : 0.055))
                                    : Qt.rgba(1, 1, 1, waitArea.pressed ? 0.22 : (waitArea.containsMouse ? 0.17 : 0.13))
                                border.width: 1
                                border.color: overlay.isLight
                                    ? Qt.rgba(0, 0, 0, 0.07)
                                    : Qt.rgba(1, 1, 1, 0.08)

                                Behavior on color {
                                    ColorAnimation { duration: 90 }
                                }

                                Text {
                                    anchors.centerIn: parent
                                    text: root.isZh ? "等待" : Tr.tr("Wait")
                                    color: overlay.ink
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13 * overlay.fontScale)
                                    font.weight: Font.Normal
                                }

                                MouseArea {
                                    id: waitArea

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: root.respond("wait")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
