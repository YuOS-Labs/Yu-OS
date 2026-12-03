pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components.misc

Singleton {
    id: root

    property bool ready: false
    property bool refreshQueued: false
    property int optimisticPercent: -1
    property string queuedDevice: ""
    property int queuedPercent: -1
    readonly property string script: Quickshell.shellPath("utils/scripts/brightness_control.py")
    property var state: ({})
    readonly property var backlight: state.outputs?.length === 1 && state.backlights?.length === 1
        && state.backlights[0].maximum > 0 ? state.backlights[0] : null

    function refresh(): void {
        if (stateRead.running)
            refreshQueued = true;
        else
            stateRead.running = true;
    }

    function requestBrightness(device: string, percent: int): void {
        optimisticPercent = percent;
        if (effect.running) {
            queuedDevice = device;
            queuedPercent = percent;
            return;
        }
        if (root.backlight && percent === root.backlight.percent && queuedPercent < 0) {
            optimisticPercent = -1;
            return;
        }
        effect.command = ["/usr/bin/python3", root.script, "brightness", device, String(percent)];
        effect.running = true;
    }

    function getMonitorForScreen(screen: ShellScreen): var {
        return variants.instances.find(monitor => monitor.modelData === screen);
    }

    function adjust(step: real): void {
        const monitor = variants.instances.find(m => Hypr.monitorFor(m.modelData)?.focused);
        if (monitor?.adjustable)
            monitor.setBrightness(monitor.brightness + step);
    }

    Variants {
        id: variants
        model: Quickshell.screens
        Monitor {}
    }

    Timer {
        running: ShellState.observeBrightness
        repeat: true
        triggeredOnStart: true
        interval: 5000
        onTriggered: stateRead.running = true
    }

    Process {
        id: stateRead
        command: ["/usr/bin/python3", root.script, "status"]
        stdout: StdioCollector { id: listing }
        onExited: exitCode => {
            if (exitCode === 0) {
                if (!effect.running && root.queuedPercent < 0)
                    root.state = JSON.parse(listing.text);
                if (!root.ready)
                    root.ready = true;
            }
            if (root.refreshQueued) {
                root.refreshQueued = false;
                stateRead.running = true;
            }
        }
    }

    Process {
        id: effect
        stdout: StdioCollector { id: result }
        onExited: exitCode => {
            let confirmed = false;
            if (exitCode === 0) {
                try {
                    const parsed = JSON.parse(result.text);
                    if (parsed?.after) {
                        root.state = parsed.after;
                        confirmed = true;
                    }
                } catch (_err) {}
            }
            if (root.queuedPercent >= 0) {
                const dev = root.queuedDevice;
                const pct = root.queuedPercent;
                root.queuedDevice = "";
                root.queuedPercent = -1;
                effect.command = ["/usr/bin/python3", root.script, "brightness", dev, String(pct)];
                effect.running = true;
                return;
            }
            root.optimisticPercent = -1;
            if (!confirmed)
                Toaster.toast(Tr.tr("Brightness change not confirmed"),
                    Tr.tr("The OS display service refused or did not confirm the action."), "error");
        }
    }

    CustomShortcut {
        name: "brightnessUp"
        description: "Increase brightness"
        onPressed: root.adjust(GlobalConfig.services.brightnessIncrement)
    }

    CustomShortcut {
        name: "brightnessDown"
        description: "Decrease brightness"
        onPressed: root.adjust(-GlobalConfig.services.brightnessIncrement)
    }

    component Monitor: QtObject {
        required property ShellScreen modelData
        readonly property bool available: root.backlight !== null
            && root.state.outputs[0].name === modelData.name
        readonly property bool adjustable: available && ShellState.controlBrightness
        readonly property real brightness: available
            ? (root.optimisticPercent >= 0 ? root.optimisticPercent : root.backlight.percent) / 100
            : 0

        function setBrightness(value: real): void {
            if (!adjustable || !Number.isFinite(value))
                return;
            const percent = Math.max(1, Math.min(100, Math.round(value * 100)));
            root.requestBrightness(root.backlight.name, percent);
        }
    }
}
