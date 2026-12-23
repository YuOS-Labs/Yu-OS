pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.Config
import Caelestia.I18n

Singleton {
    id: root

    property bool ready: false
    property bool refreshQueued: false
    property var state: ({})
    readonly property list<var> sinks: state.sinks ?? []
    readonly property list<var> sources: state.sources ?? []
    readonly property list<var> streams: state.streams ?? []
    readonly property var sink: sinks.find(node => node.id === state.defaults?.output?.id) ?? (sinks[0] ?? null)
    readonly property var source: sources.find(node => node.id === state.defaults?.input?.id) ?? (sources[0] ?? null)
    property bool localMuted: false
    property real localVolume: 0.5
    property bool hasPendingOutput: false
    property var queuedEffect: null
    readonly property bool muted: hasPendingOutput ? localMuted : (state.defaults?.output?.volume?.muted ?? localMuted)
    readonly property bool sourceMuted: state.defaults?.input?.volume?.muted ?? false
    readonly property real volume: hasPendingOutput ? localVolume : (state.defaults?.output?.volume?.linear ?? localVolume)
    readonly property real sourceVolume: state.defaults?.input?.volume?.linear ?? 0.5
    readonly property string script: Quickshell.shellPath("utils/scripts/audio_control.py")
    readonly property bool canSetOutput: true
    readonly property bool canSetInput: true
    readonly property bool canRoute: true

    function setVolume(value: real): void {
        const clamped = Math.max(0, Math.min(1.5, GlobalConfig.services.maxVolume, value));
        const pct = Math.round(100 * clamped);
        const currentPct = Math.round(100 * volume);
        if (pct === currentPct && (pct === 0 || !muted))
            return;
        localVolume = clamped;
        if (clamped > 0)
            localMuted = false;
        hasPendingOutput = true;
        apply("output-volume", "--value", pct);
    }

    function setSourceVolume(value: real): void {
        if (canSetInput)
            apply("input-volume", "--value", Math.round(100 * Math.max(0, Math.min(1, value))));
    }

    function incrementVolume(amount: real): void {
        setVolume(volume + (amount || GlobalConfig.services.audioIncrement));
    }

    function decrementVolume(amount: real): void {
        setVolume(volume - (amount || GlobalConfig.services.audioIncrement));
    }

    function incrementSourceVolume(amount: real): void {
        setSourceVolume(sourceVolume + (amount || GlobalConfig.services.audioIncrement));
    }

    function decrementSourceVolume(amount: real): void {
        setSourceVolume(sourceVolume - (amount || GlobalConfig.services.audioIncrement));
    }

    function setAudioSink(node: var): void {
        if (canRoute && node?.id)
            apply("output-default", "--target", node.id);
    }

    function setAudioSource(node: var): void {
        if (canRoute && node?.id)
            apply("input-default", "--target", node.id);
    }

    function setMuted(input: bool, value: bool): void {
        if (!input) {
            localVolume = state.defaults?.output?.volume?.linear ?? localVolume;
            localMuted = value;
            hasPendingOutput = true;
        }
        apply(input ? "input-mute" : "output-mute", "--value", value ? "on" : "off");
    }

    function deviceName(device: var): string {
        return device.description === "Yu OS Echo-Cancelled Microphone" ? Tr.tr("Yu OS Echo-Cancelled Microphone") : device.description;
    }

    function getStreamName(stream: var): string {
        return stream.application_name || stream.description || stream.name || Tr.tr("Unknown audio stream");
    }

    function refresh(): void {
        if (stateRead.running)
            refreshQueued = true;
        else
            stateRead.running = true;
    }

    function apply(action: string, field: string, value: var): void {
        if (effect.running) {
            queuedEffect = { action, field, value };
            return;
        }
        effect.activeAction = action;
        effect.activeValue = value;
        effect.command = ["/usr/bin/python3", root.script, action, field, String(value)];
        effect.running = true;
    }

    Timer {
        running: ShellState.observeAudio
        repeat: true
        triggeredOnStart: true
        interval: 3000
        onTriggered: stateRead.running = true
    }

    Process {
        id: stateRead

        command: ["/usr/bin/python3", root.script, "status"]
        stdout: StdioCollector { id: listing }
        onExited: exitCode => {
            if (exitCode === 0) {
                if (!effect.running && root.queuedEffect === null && !root.hasPendingOutput)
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

        property string activeAction: ""
        property var activeValue: null
        property int lastSoundPercent: -1
        property double lastSoundMs: 0
        stdout: StdioCollector { id: result }
        onExited: exitCode => {
            const finishedAction = activeAction;
            const finishedValue = Number(activeValue);
            if (exitCode === 0) {
                try {
                    const parsed = JSON.parse(result.text);
                    if (parsed?.after) {
                        root.state = parsed.after;
                        if (!root.ready)
                            root.ready = true;
                    }
                } catch (_err) {}
                if (finishedAction === "output-volume" && finishedValue > 0) {
                    const now = Date.now();
                    const settled = root.queuedEffect === null;
                    if (finishedValue !== lastSoundPercent && (settled || now - lastSoundMs >= 150)) {
                        lastSoundPercent = finishedValue;
                        lastSoundMs = now;
                        Sounds.play("volume", 0.72);
                    }
                }
            }
            if (root.queuedEffect !== null) {
                const next = root.queuedEffect;
                root.queuedEffect = null;
                activeAction = next.action;
                activeValue = next.value;
                effect.command = ["/usr/bin/python3", root.script, next.action, next.field, String(next.value)];
                effect.running = true;
                return;
            }
            activeAction = "";
            activeValue = null;
            lastSoundPercent = -1;
            root.hasPendingOutput = false;
        }
    }
}
