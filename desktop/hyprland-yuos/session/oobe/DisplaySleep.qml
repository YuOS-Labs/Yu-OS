import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.UPower
import Quickshell.Wayland

// Turns the displays off on an unused login screen, where no desktop does it.
Scope {
    id: root

    property bool dark: false
    onDarkChanged: {
        apply();
        wake.running = dark;
    }

    function apply(): void {
        if (displays.running)
            return;
        displays.applied = dark;
        displays.running = true;
    }

    IdleMonitor {
        id: idle
        timeout: 300
        onIsIdleChanged: root.dark = isIdle
    }

    // The same default as a desktop on battery.
    IdleMonitor {
        enabled: UPower.onBattery
        timeout: 1800
        onIsIdleChanged: {
            if (isIdle)
                Quickshell.execDetached(["/usr/bin/systemctl", "suspend"]);
        }
    }

    Process {
        id: displays
        property bool applied: false
        command: ["/bin/sh", "-c", `for name in $(wlr-randr | sed -n 's/^\\([^ ]\\{1,\\}\\) .*/\\1/p'); do
            wlr-randr --output "$name" "$1"
        done`, "sh", applied ? "--off" : "--on"]
        // The state may have changed again meanwhile.
        onExited: {
            if (applied !== root.dark)
                root.apply();
        }
    }

    // Opening the lid is not input, so show the screen after each wake too.
    Process {
        id: wake
        command: ["/usr/bin/busctl", "--system", "wait", "/org/freedesktop/login1",
                  "org.freedesktop.login1.Manager", "PrepareForSleep"]
        stdout: StdioCollector {
            id: phase
        }
        onExited: {
            if (/false/.test(phase.text)) {
                root.dark = false;
                awake.restart();
            } else if (root.dark) {
                running = true;
            }
        }
    }
    Timer {
        id: awake
        interval: 300000
        onTriggered: root.dark = idle.isIdle
    }
}
