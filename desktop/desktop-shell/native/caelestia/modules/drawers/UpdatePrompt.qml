pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import qs.services

// Asks to restart for updates.
QuietPopup {
    id: root

    property bool picking: false
    property real pickedAt: 0
    readonly property bool isZh: UpdateRestart.isZh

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

    shown: UpdateRestart.shown
    onVisibleChanged: picking = false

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

        QuietAction {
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
        QuietAction {
            visible: !root.picking
            text: root.isZh ? "选择时间" : Tr.tr("Pick a time")
            onClicked: {
                root.pick(new Date().setHours(23, 0, 0, 0));
                root.picking = true;
            }
        }
        QuietAction {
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
