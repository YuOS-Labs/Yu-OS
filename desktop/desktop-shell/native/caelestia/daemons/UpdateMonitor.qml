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

// When Yu OS updates wait for a restart, ask like Windows' "Restart required (estimate:
// N min)": restart now, pick a time, or snooze. It asks again at every sign-in.
Scope {
    id: root

    // "install" when a prepared update installs at the next restart, "finish" when
    // installed updates take effect then, "" when nothing waits for a restart.
    property string pending: ""
    property int estimateMinutes: 1
    // Restart time logind has scheduled, in ms since the epoch; 0 when none.
    property real scheduledAt: 0
    property real snoozedUntil: 0
    property bool picking: false
    property real pickedAt: 0
    property real now: Date.now()

    readonly property bool isZh: `${Qt.locale().name || Quickshell.env("LANG") || ""}`.toLowerCase().startsWith("zh")
    readonly property bool reminding: scheduledAt > 0 && scheduledAt - now <= 15 * 60000
    readonly property bool shown: pending !== "" && now >= snoozedUntil && (scheduledAt === 0 || reminding)
    readonly property real earliest: halfHourAfter(now + 15 * 60000)
    readonly property real latest: now + 5 * 24 * 3600000

    readonly property var targetScreen: {
        for (const s of Screens.screens)
            if (Hypr.monitorFor(s)?.focused)
                return s;
        return Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    function halfHourAfter(time: real): real {
        const d = new Date(time);
        d.setSeconds(0, 0);
        d.setMinutes(d.getMinutes() <= 30 ? 30 : 60);
        return d.getTime();
    }

    function when(time: real): string {
        const d = new Date(time);
        const today = new Date(now);
        today.setHours(0, 0, 0, 0);
        const days = Math.floor((d.getTime() - today.getTime()) / 86400000);
        const day = days === 0 ? (isZh ? "今天" : Tr.tr("Today"))
            : days === 1 ? (isZh ? "明天" : Tr.tr("Tomorrow"))
            : Qt.locale().dayName(d.getDay(), Locale.LongFormat);
        return `${day} ${d.toLocaleTimeString(Qt.locale(), Locale.ShortFormat)}`;
    }

    function pick(): void {
        const tonight = new Date(now);
        tonight.setHours(23, 0, 0, 0);
        pickedAt = tonight.getTime() >= earliest ? tonight.getTime() : earliest;
        picking = true;
    }

    function step(halfHours: int): void {
        pickedAt = Math.min(latest, Math.max(earliest, pickedAt + halfHours * 1800000));
    }

    function schedule(): void {
        scheduler.at = pickedAt;
        scheduler.command = ["/usr/bin/systemctl", "reboot", "--no-wall",
            `--when=${Qt.formatDateTime(new Date(pickedAt), "yyyy-MM-dd HH:mm:ss")}`];
        scheduler.running = true;
    }

    function snooze(): void {
        picking = false;
        snoozedUntil = Date.now() + 3600000;
    }

    function parse(text: string): void {
        const values = {};
        for (const line of text.split("\n")) {
            const at = line.indexOf("=");
            if (at > 0)
                values[line.slice(0, at)] = line.slice(at + 1).trim();
        }
        pending = values.pending ?? "";

        // systemd-analyze prints the last boot as e.g. "21.517s" or "1min 5.1s".
        const boot = /(?:(\d+)min\s*)?([\d.]+)s/.exec(values.boot ?? "");
        let seconds = boot ? Number(boot[1] ?? 0) * 60 + Number(boot[2]) : 60;
        // The last APT transaction that upgraded Yu OS, for installs that run at restart.
        const install = (values.install ?? "").split(" ").map(t => Date.parse(t));
        if (pending === "install" && install.length === 2 && install[1] > install[0])
            seconds += (install[1] - install[0]) / 1000;
        estimateMinutes = Math.max(1, Math.ceil(seconds / 60));

        // busctl: (st) "reboot" <µs since the epoch>, or an empty type when none.
        const scheduled = /"reboot" (\d+)/.exec(values.scheduled ?? "");
        scheduledAt = scheduled ? Number(scheduled[1]) / 1000 : 0;
    }

    Process {
        id: scan

        command: ["/bin/sh", "-c", `
            if [ "$(readlink /system-update 2>/dev/null)" = /var/lib/yuos-updates ]; then
                echo pending=install
            elif [ -e /run/reboot-required ] || find /proc/[0-9]*/exe -maxdepth 0 -user "$(id -u)" -lname '* (deleted)' -printf '%l\\n' 2>/dev/null \\
                    | grep -E '^/usr/(local/bin|lib/yuos)/' | grep -qv '^/usr/lib/yuos/apps/'; then
                echo pending=finish
            fi
            echo "boot=$(systemd-analyze 2>/dev/null | sed -n '1s/.*= //p')"
            awk '/^Start-Date/{s=$2"T"$3} /^End-Date/{e=$2"T"$3} /yuos-core:/{u=1} /^$/{if(u)l=s" "e; u=0} END{if(u)l=s" "e; print "install="l}' /var/log/apt/history.log 2>/dev/null
            echo "scheduled=$(busctl --system get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager ScheduledShutdown 2>/dev/null)"
        `]
        stdout: StdioCollector {
            onStreamFinished: root.parse(text)
        }
    }

    Process {
        id: scheduler

        property real at: 0

        onExited: exitCode => {
            if (exitCode === 0) {
                root.scheduledAt = at;
                root.picking = false;
                Toaster.toast(root.isZh ? `将于${root.when(at)} 重启` : Tr.tr("Restart scheduled for %1").arg(root.when(at)),
                    "", "schedule", Toast.Info);
            } else {
                Toaster.toast(root.isZh ? "未能安排重启" : Tr.tr("Restart not scheduled"),
                    root.isZh ? "系统没有确认这次安排。" : Tr.tr("The OS did not confirm the scheduled restart."), "error");
            }
        }
    }

    Timer {
        interval: 60000
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: {
            root.now = Date.now();
            scan.running = true;
        }
    }

    Variants {
        model: root.shown && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isLight: Quiet.light
            readonly property real fontScale: GlobalConfig.appearance.font.scale
            readonly property string fontFamily: "Inter"
            readonly property color ink: isLight ? "#1d1d1f" : "#f5f5f7"
            readonly property color dim: isLight ? "#555861" : "#a8aab3"
            readonly property color glassTop: isLight ? Qt.rgba(0.980, 0.982, 0.990, 0.88) : Qt.rgba(0.205, 0.208, 0.226, 0.88)
            readonly property color glassBottom: isLight ? Qt.rgba(0.942, 0.946, 0.958, 0.84) : Qt.rgba(0.152, 0.155, 0.170, 0.84)
            // Room for the card's shadow; the card sits 12 px from the screen's right edge.
            readonly property int padLeft: 40
            readonly property int padTop: 16
            readonly property int padRight: 12
            readonly property int padBottom: 48

            property real reveal: 0

            screen: modelData
            name: "yuos-update"
            anchors {
                top: true
                right: true
            }
            margins.top: Math.max(0, Quiet.barReservedExtent + 10 - padTop)
            implicitWidth: padLeft + card.width + padRight
            implicitHeight: padTop + card.height + padBottom
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
            exclusiveZone: 0

            BackgroundEffect.blurRegion: Region {
                item: overlay.reveal > 0.05 ? frame : null
                radius: frame.radius
            }

            mask: Region {
                item: card
            }

            Component.onCompleted: reveal = 1

            Behavior on reveal {
                NumberAnimation {
                    duration: 160
                    easing.type: Easing.OutCubic
                }
            }

            Item {
                id: card

                x: overlay.padLeft
                y: overlay.padTop
                width: Math.round(340 * overlay.fontScale)
                height: content.implicitHeight + 32
                opacity: overlay.reveal
                transform: Translate {
                    y: (1 - overlay.reveal) * -8
                }

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 32
                    spread: -2
                    offset: Qt.vector2d(0, 12)
                    color: Qt.rgba(0, 0, 0, overlay.isLight ? 0.16 : 0.48)
                }

                ClippingRectangle {
                    id: frame

                    anchors.fill: parent
                    radius: 18
                    color: "transparent"
                    border.width: 1
                    border.color: overlay.isLight ? Qt.rgba(0, 0, 0, 0.10) : Qt.rgba(1, 1, 1, 0.16)

                    Rectangle {
                        anchors.fill: parent
                        radius: frame.radius
                        gradient: Gradient {
                            GradientStop { position: 0; color: overlay.glassTop }
                            GradientStop { position: 1; color: overlay.glassBottom }
                        }
                    }

                    ColumnLayout {
                        id: content

                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.margins: 16
                        spacing: 14

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 12

                            Image {
                                Layout.preferredWidth: 40
                                Layout.preferredHeight: 40
                                source: Quiet.appIcon("yuos-settings", "")
                                sourceSize: Qt.size(96, 96)
                                fillMode: Image.PreserveAspectFit
                                smooth: true
                                mipmap: true
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2

                                Text {
                                    Layout.fillWidth: true
                                    text: root.pending === "install"
                                        ? (root.isZh ? "重启以安装更新" : Tr.tr("Restart to install updates"))
                                        : (root.isZh ? "重启以完成更新" : Tr.tr("Restart to finish updating"))
                                    color: overlay.ink
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13.5 * overlay.fontScale)
                                    font.weight: Font.DemiBold
                                    elide: Text.ElideRight
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: {
                                        const estimate = root.isZh ? `预计 ${root.estimateMinutes} 分钟` : Tr.tr("Estimate: %1 min").arg(root.estimateMinutes);
                                        if (!root.reminding)
                                            return estimate;
                                        const at = root.when(root.scheduledAt);
                                        return root.isZh ? `将于${at} 重启 · ${estimate}` : `${Tr.tr("Restarts %1").arg(at)} · ${estimate}`;
                                    }
                                    color: overlay.dim
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(11.5 * overlay.fontScale)
                                    elide: Text.ElideRight
                                }
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            visible: root.picking
                            spacing: 8

                            PillButton {
                                Layout.fillWidth: false
                                Layout.preferredWidth: 28
                                label: "‹"
                                onClicked: root.step(-1)
                            }

                            Text {
                                Layout.fillWidth: true
                                text: root.when(root.pickedAt)
                                color: overlay.ink
                                font.family: overlay.fontFamily
                                font.pixelSize: Math.round(13 * overlay.fontScale)
                                font.weight: Font.Medium
                                horizontalAlignment: Text.AlignHCenter
                            }

                            PillButton {
                                Layout.fillWidth: false
                                Layout.preferredWidth: 28
                                label: "›"
                                onClicked: root.step(1)
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 8

                            PillButton {
                                visible: root.picking
                                label: root.isZh ? "取消" : Tr.tr("Cancel")
                                onClicked: root.picking = false
                            }

                            PillButton {
                                visible: root.picking
                                primary: true
                                label: root.isZh ? "安排重启" : Tr.tr("Schedule")
                                onClicked: root.schedule()
                            }

                            PillButton {
                                visible: !root.picking && !root.reminding
                                label: root.isZh ? "稍后提醒" : Tr.tr("Snooze")
                                onClicked: root.snooze()
                            }

                            PillButton {
                                visible: !root.picking
                                label: root.isZh ? "选择时间" : Tr.tr("Pick a time")
                                onClicked: root.pick()
                            }

                            PillButton {
                                visible: !root.picking
                                primary: true
                                label: root.isZh ? "立即重启" : Tr.tr("Restart now")
                                onClicked: Power.request("reboot")
                            }
                        }
                    }
                }
            }
        }
    }

    component PillButton: Rectangle {
        id: pill

        required property string label
        property bool primary: false
        signal clicked

        Layout.fillWidth: true
        Layout.preferredWidth: 1
        implicitHeight: 28
        radius: 7
        border.width: 1
        border.color: primary ? Qt.rgba(0, 0, 0, 0.08) : (Quiet.light ? Qt.rgba(0, 0, 0, 0.07) : Qt.rgba(1, 1, 1, 0.08))
        color: Quiet.light
            ? Qt.rgba(0, 0, 0, area.pressed ? 0.11 : (area.containsMouse ? 0.075 : 0.055))
            : Qt.rgba(1, 1, 1, area.pressed ? 0.22 : (area.containsMouse ? 0.17 : 0.13))
        gradient: primary ? blue : undefined

        Gradient {
            id: blue

            GradientStop {
                position: 0
                color: area.pressed ? "#0055E0" : (area.containsMouse ? "#338FFF" : "#2482FF")
            }
            GradientStop {
                position: 1
                color: area.pressed ? "#0046BD" : (area.containsMouse ? "#0A6BFF" : "#0062FF")
            }
        }

        Text {
            anchors.centerIn: parent
            width: parent.width - 8
            text: pill.label
            color: pill.primary ? "white" : (Quiet.light ? "#1d1d1f" : "#f5f5f7")
            font.family: "Inter"
            font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
            font.weight: pill.primary ? Font.Medium : Font.Normal
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
        }

        MouseArea {
            id: area

            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: pill.clicked()
        }
    }
}
