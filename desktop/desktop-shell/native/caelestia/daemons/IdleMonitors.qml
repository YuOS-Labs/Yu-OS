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

    readonly property string choices: `${Quickshell.env("HOME")}/.config/cosmic/com.yuos.Idle/v1`
    readonly property bool hasPlayer: Players.list.some(p => p.isPlaying)
    readonly property bool enabled: UserSwitch.onScreen && !(GlobalConfig.general.idle.inhibitWhenAudio && hasPlayer)

    function setDisplays(state: string): void {
        Quickshell.execDetached(["/usr/bin/hyprctl", "dispatch", `hl.dsp.dpms({ action = "${state}" })`]);
    }

    // The owner's choice in milliseconds, or the system default until they make one. null is never.
    component IdleTime: Scope {
        id: time

        required property string key
        readonly property var ms: {
            const value = /\d+/.exec(own.loaded ? own.text() : standard.text());
            return value ? Number(value[0]) : null;
        }

        FileView {
            id: own

            path: folder.running ? "" : `${root.choices}/${time.key}`
            watchChanges: true
            printErrors: false
            onFileChanged: reload()
        }

        FileView {
            id: standard

            path: `/usr/share/cosmic/com.yuos.Idle/v1/${time.key}`
        }
    }

    // An IdleMonitor goes silent once its timeout changes, so each time gets a new one.
    component IdleAction: Variants {
        id: action

        property var ms
        signal idle()
        signal active()

        model: ms > 0 ? [ms] : []

        IdleMonitor {
            required property real modelData

            enabled: root.enabled
            timeout: modelData / 1000
            onIsIdleChanged: isIdle ? action.idle() : action.active()
        }
    }

    // A folder that does not exist yet cannot be watched.
    Process {
        id: folder

        running: true
        command: ["/usr/bin/mkdir", "-p", root.choices]
    }

    IdleTime {
        id: displayOff

        key: "screen_off_time"
    }

    IdleTime {
        id: lockDelay

        key: "lock_delay"
    }

    IdleTime {
        id: sleepOnAc

        key: "suspend_on_ac_time"
    }

    IdleTime {
        id: sleepOnBattery

        key: "suspend_on_battery_time"
    }

    IdleAction {
        ms: displayOff.ms > 0 && lockDelay.ms !== null ? displayOff.ms + lockDelay.ms : null
        onIdle: ScreenLock.request()
    }

    IdleAction {
        ms: displayOff.ms
        onIdle: root.setDisplays("off")
        onActive: root.setDisplays("on")
    }

    IdleAction {
        ms: UPower.onBattery ? sleepOnBattery.ms : sleepOnAc.ms
        onIdle: sleep.running = true
    }

    Process {
        id: sleep

        command: ["/bin/sh", "-c", "systemctl suspend-then-hibernate || systemctl suspend"]
    }

    Connections {
        target: SessionManager

        function onAboutToSleep(): void {
            if (GlobalConfig.general.idle.lockBeforeSleep)
                ScreenLock.request();
        }
    }
}
