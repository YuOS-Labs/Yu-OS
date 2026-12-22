pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

// Asks to restart for updates, where QuietMenu opens and in its style. It never takes the
// keyboard, and steps aside while the menu or a fullscreen window is open.
StyledWindow {
    id: root

    required property StyledWindow bar
    required property QuietMenu menu
    property bool picking: false
    property real pickedAt: 0

    readonly property bool isZh: UpdateRestart.isZh
    readonly property bool opened: UpdateRestart.shown && bar.screen?.name === Quiet.primaryDisplayName && menu.page === "" && !bar.hasFullscreen
    readonly property bool fromBottom: Quiet.barPosition === "bottom" || Quiet.barVertical
    readonly property int slideDistance: 4
    property real reveal: opened ? 1 : 0

    function time(at: real): string {
        return Tr.formatDateTime(new Date(at), "hh:mm");
    }

    function day(at: real): string {
        const midnight = new Date(UpdateRestart.now);
        midnight.setHours(0, 0, 0, 0);
        const days = Math.floor((at - midnight.getTime()) / 86400000);
        return days === 0 ? (isZh ? "今天" : Tr.tr("Today"))
            : days === 1 ? (isZh ? "明天" : Tr.tr("Tomorrow"))
            : Qt.locale().dayName(new Date(at).getDay(), Locale.LongFormat);
    }

    // Half hours, from 15 minutes to six days ahead.
    function pick(at: real): void {
        const earliest = Math.ceil((Date.now() + 15 * 60000) / 1800000) * 1800000;
        pickedAt = Math.max(earliest, Math.min(earliest + 6 * 86400000, at));
    }

    function shift(days: int, minutes: int): void {
        const at = new Date(pickedAt);
        at.setDate(at.getDate() + days);
        at.setMinutes(at.getMinutes() + minutes);
        pick(at.getTime());
    }

    name: "yuos-top-menu"
    visible: opened || reveal > 0
    onVisibleChanged: picking = false
    anchors {
        top: !root.fromBottom
        bottom: root.fromBottom
        left: Quiet.barPosition === "left"
        right: Quiet.barPosition !== "left"
    }
    margins {
        top: root.fromBottom ? 0 : root.menu.barOffset + 6 - root.slideDistance
        bottom: !root.fromBottom ? 0 : (Quiet.barVertical ? 8 : root.menu.barOffset + 6) - root.slideDistance
        left: Quiet.barPosition === "left" ? root.menu.barOffset + 6 : 0
        right: Quiet.barPosition === "right" ? root.menu.barOffset + 6 : root.menu.capsuleRightMargin
    }
    exclusiveZone: 0
    implicitWidth: 348
    implicitHeight: content.implicitHeight + 28 + slideDistance
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        item: root.reveal > 0.08 ? surface : null
        radius: surface.radius
    }

    mask: Region {
        item: root.opened ? surface : null
    }

    Behavior on reveal {
        Anim { type: Anim.FastEffects }
    }

    QuietSurface {
        id: surface

        width: parent.width
        height: parent.height - root.slideDistance
        y: root.slideDistance * (root.fromBottom ? 1 - root.reveal : root.reveal)
        opacity: root.reveal
        radius: 14
        border.color: Quiet.barPalette.light
            ? Qt.rgba(0, 0, 0, 0.09)
            : Qt.rgba(1, 1, 1, 0.18)
        gradient: Gradient {
            GradientStop { position: 0; color: Quiet.menuSurfaceTop }
            GradientStop { position: 1; color: Quiet.menuSurfaceBottom }
        }

        ColumnLayout {
            id: content

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 14
            spacing: 8

            QuietNotification {
                Layout.fillWidth: true
                appName: root.isZh ? "系统更新" : Tr.tr("System Updates")
                summary: UpdateRestart.pending === "install"
                    ? (root.isZh ? "重启以安装更新" : Tr.tr("Restart to install updates"))
                    : (root.isZh ? "重启以完成更新" : Tr.tr("Restart to finish updating"))
                body: {
                    if (UpdateRestart.reminding)
                        return root.isZh ? `将于 ${root.time(UpdateRestart.scheduledAt)} 重启` : Tr.tr("Restarts at %1").arg(root.time(UpdateRestart.scheduledAt));
                    return root.isZh ? `预计 ${UpdateRestart.estimateMinutes} 分钟` : Tr.tr("Estimate: %1 min").arg(UpdateRestart.estimateMinutes);
                }
            }

            RowLayout {
                visible: root.picking
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 8

                Stepper {
                    text: root.day(root.pickedAt)
                    onStepped: delta => root.shift(delta, 0)
                }
                Stepper {
                    text: root.time(root.pickedAt)
                    onStepped: delta => root.shift(0, delta * 30)
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: root.picking ? 0 : 4
                spacing: 8

                ActionButton {
                    highlighted: true
                    text: root.picking
                        ? (root.isZh ? "安排重启" : Tr.tr("Schedule"))
                        : (root.isZh ? "立即重启" : Tr.tr("Restart now"))
                    onClicked: {
                        if (root.picking)
                            UpdateRestart.schedule(root.pickedAt);
                        else
                            Power.request("reboot");
                    }
                }
                ActionButton {
                    visible: !root.picking
                    text: root.isZh ? "选择时间" : Tr.tr("Pick a time")
                    onClicked: {
                        root.pick(new Date().setHours(23, 0, 0, 0));
                        root.picking = true;
                    }
                }
                ActionButton {
                    text: root.picking
                        ? (root.isZh ? "取消" : Tr.tr("Cancel"))
                        : (root.isZh ? "稍后提醒" : Tr.tr("Snooze"))
                    onClicked: {
                        if (root.picking)
                            root.picking = false;
                        else
                            UpdateRestart.snooze();
                    }
                }
            }
        }
    }

    // Colored like the control center's tiles.
    component ActionButton: QuietButton {
        id: action

        Layout.fillWidth: true
        Layout.preferredWidth: 1
        font.weight: Font.Medium
        contentItem: Text {
            text: action.text
            textFormat: Text.PlainText
            color: action.highlighted ? "#ffffff" : Quiet.ink
            font: action.font
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        background: Rectangle {
            implicitHeight: 34
            radius: 10
            color: action.highlighted ? Quiet.accent : (action.hovered ? Quiet.selected : Quiet.field)
            border.width: action.highlighted ? 0 : 1
            border.color: Quiet.line
        }
    }

    component Stepper: Rectangle {
        id: stepper

        property alias text: label.text
        signal stepped(delta: int)

        Layout.fillWidth: true
        Layout.preferredWidth: 1
        implicitHeight: 34
        radius: 10
        color: Quiet.field
        border.width: 1
        border.color: Quiet.line

        RowLayout {
            anchors.fill: parent
            anchors.margins: 3
            spacing: 0

            QuietButton {
                Layout.fillHeight: true
                implicitWidth: 28
                padding: 0
                text: "\u2039"
                font.pixelSize: Math.round(17 * GlobalConfig.appearance.font.scale)
                onClicked: stepper.stepped(-1)
            }
            Text {
                id: label

                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                color: Quiet.ink
                font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                font.weight: Font.Medium
                elide: Text.ElideRight
            }
            QuietButton {
                Layout.fillHeight: true
                implicitWidth: 28
                padding: 0
                text: "\u203a"
                font.pixelSize: Math.round(17 * GlobalConfig.appearance.font.scale)
                onClicked: stepper.stepped(1)
            }
        }
    }
}
