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
    readonly property bool muted: state.defaults?.output?.volume?.muted ?? localMuted
    readonly property bool sourceMuted: state.defaults?.input?.volume?.muted ?? false
    readonly property real volume: state.defaults?.output?.volume?.linear ?? localVolume
    readonly property real sourceVolume: state.defaults?.input?.volume?.linear ?? 0.5
    readonly property string script: Quickshell.shellPath("utils/scripts/audio_control.py")
    readonly property bool canSetOutput: true
    readonly property bool canSetInput: true
    readonly property bool canRoute: true

    function setVolume(value: real): void {
        const clamped = Math.max(0, Math.min(1.5, GlobalConfig.services.maxVolume, value));
        localVolume = clamped;
        if (clamped > 0)
            localMuted = false;
        apply("output-volume", "--value", Math.round(100 * clamped));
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
        if (!input)
            localMuted = value;
        apply(input ? "input-mute" : "output-mute", "--value", value ? "on" : "off");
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
        if (effect.pending)
            return;
        effect.pending = true;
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

        property bool pending: false
        stdout: StdioCollector { id: result }
        onExited: exitCode => {
            pending = false;
            stateRead.running = true;
        }
        onRunningChanged: {
            if (pending && !running)
                pending = false;
        }
    }
}
