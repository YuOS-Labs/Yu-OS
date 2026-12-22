pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Services.UPower
import Caelestia.Config
import Caelestia.Services
import qs.services

Scope {
    id: root

    readonly property bool hasPlayer: Players.list.some(p => p.isPlaying)
    readonly property bool isCharging: !UPower.onBattery
    readonly property bool enabled: !(GlobalConfig.general.idle.inhibitWhenAudio && hasPlayer)

    function handleIdleAction(action: var): void {
        if (!action)
            return;

        if (action === "lock")
            ScreenLock.request();
        else if (action === "dpms off")
            Quickshell.execDetached(["/usr/bin/hyprctl", "dispatch", 'hl.dsp.dpms({ action = "off" })']);
        else if (action === "dpms on")
            Quickshell.execDetached(["/usr/bin/hyprctl", "dispatch", 'hl.dsp.dpms({ action = "on" })']);
        else if (action === "suspend-ac" || action === "suspend-battery")
            sleep.running = true;
    }

    Connections {
        target: SessionManager

        function onAboutToSleep(): void {
            if (GlobalConfig.general.idle.lockBeforeSleep)
                ScreenLock.request();
        }
    }

    Process {
        id: sleep

        command: ["/bin/sh", "-c", "systemctl suspend-then-hibernate || systemctl suspend"]
    }

    Variants {
        model: GlobalConfig.general.idle.timeouts.values

        IdleMonitor {
            required property var modelData

            enabled: {
                if (!UserSwitch.onScreen || !root.enabled || !(modelData.enabled ?? true))
                    return false;
                if (modelData.inhibitWhenAudio && root.hasPlayer)
                    return false;
                if (modelData.inhibitWhenCharging && root.isCharging)
                    return false;
                if (modelData.idleAction === "suspend-ac" && !root.isCharging)
                    return false;
                if (modelData.idleAction === "suspend-battery" && root.isCharging)
                    return false;
                return true;
            }
            timeout: modelData.timeout
            respectInhibitors: modelData.respectInhibitors ?? true
            onIsIdleChanged: root.handleIdleAction(isIdle ? modelData.idleAction : modelData.returnAction)
        }
    }
}
