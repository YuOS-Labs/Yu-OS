import QtQuick
import Quickshell
import Quickshell.Wayland
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

// What to do about the notifications of an app, opened from one of them.
PointerMenu {
    id: root

    property string appName
    property real mutedUntil

    signal settingsRequested

    function openFor(name: string, x: real, y: real): void {
        appName = name;
        mutedUntil = Quiet.notificationsMutedUntil(name);
        open(x, y);
    }

    function mute(until: real): void {
        close();
        Notifs.mute(appName, until);
    }

    // It covers the same area as the windows of the notifications.
    WlrLayershell.exclusionMode: ExclusionMode.Normal
    exclusiveZone: 0

    MenuRow {
        visible: root.mutedUntil === 0
        label: Tr.tr("Mute for 1 hour")
        highlight: root.highlight
        onClicked: root.mute(Date.now() + 3600000)
    }
    MenuRow {
        visible: root.mutedUntil === 0
        label: Tr.tr("Mute until tomorrow")
        highlight: root.highlight
        onClicked: root.mute(new Date().setHours(24, 0, 0, 0))
    }
    MenuRow {
        visible: root.mutedUntil > 0
        label: Tr.tr("Allow notifications")
        highlight: root.highlight
        onClicked: root.mute(0)
    }
    MenuRow {
        visible: root.mutedUntil < Infinity
        label: Tr.tr("Turn off for this App")
        highlight: root.highlight
        onClicked: root.mute(Infinity)
    }
    MenuLine {}
    MenuRow {
        label: Tr.tr("Notification settings…")
        highlight: root.highlight
        onClicked: {
            root.close();
            root.settingsRequested();
        }
    }
}
