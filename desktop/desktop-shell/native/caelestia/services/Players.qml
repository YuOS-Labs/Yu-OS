pragma Singleton

import QtQml
import Quickshell
import Quickshell.Io
import Quickshell.Services.Mpris
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import qs.components.misc

Singleton {
    id: root

    function isUsable(player: MprisPlayer): bool {
        if (!player)
            return false;
        // Read reactive properties unconditionally so QML tracks changes when playback starts/stops.
        const playing = player.isPlaying;
        const state = player.playbackState;
        const title = (player.trackTitle || "").trim();
        const controllable = player.canTogglePlaying || player.canPlay || player.canPause;
        if (player.dbusName === "org.mpris.MediaPlayer2.playerctld")
            return false;
        if (playing)
            return true;
        if (state === MprisPlaybackState.Stopped)
            return false;
        return title !== "" && controllable;
    }

    readonly property list<MprisPlayer> list: Mpris.players.values.filter(p => isUsable(p))
    readonly property MprisPlayer active: {
        const manual = isUsable(props.manualActive) ? props.manualActive : null;
        return manual
            ?? list.find(p => p.isPlaying)
            ?? list.find(p => getIdentity(p) === GlobalConfig.services.defaultPlayer)
            ?? list[0]
            ?? null;
    }
    property alias manualActive: props.manualActive

    function getIdentity(player: MprisPlayer): string {
        if (!player)
            return "";
        const alias = GlobalConfig.services.playerAliases.values.find(a => a.from === player.identity);
        return alias?.to ?? player.identity;
    }

    function getArtUrl(player: MprisPlayer): string {
        if (!player)
            return "";
        if (player.trackArtUrl)
            return player.trackArtUrl;

        const url = player.metadata["xesam:url"] ?? "";
        if (url.startsWith("https://www.youtube.com/watch")) {
            // Fallback for youtube
            const id = url.match(/[?&]v=([\w-]{11})/)?.[1];
            return id ? `https://img.youtube.com/vi/${id}/hqdefault.jpg` : "";
        }
        return "";
    }

    function play(): void {
        const active = root.active;
        if (active?.canPlay)
            active.play();
    }

    function pause(): void {
        const active = root.active;
        if (active?.canPause)
            active.pause();
    }

    function playPause(): void {
        const active = root.active;
        if (!active)
            return;
        if (active.canTogglePlaying)
            active.togglePlaying();
        else if (active.isPlaying && active.canPause)
            active.pause();
        else if (!active.isPlaying && active.canPlay)
            active.play();
    }

    function previous(): void {
        const active = root.active;
        if (active?.canGoPrevious)
            active.previous();
    }

    function next(): void {
        const active = root.active;
        if (active?.canGoNext)
            active.next();
    }

    function stop(): void {
        root.active?.stop();
    }

    Connections {
        target: UserSwitch

        function onOnScreenChanged(): void {
            if (!UserSwitch.onScreen)
                root.list.filter(player => player.isPlaying && player.canPause).forEach(player => player.pause());
        }
    }

    PersistentProperties {
        id: props

        property MprisPlayer manualActive

        reloadableId: "players"
    }

    // qmllint disable unresolved-type
    CustomShortcut {
        // qmllint enable unresolved-type
        name: "mediaToggle"
        description: "Toggle media playback"
        onPressed: root.playPause()
    }

    // qmllint disable unresolved-type
    CustomShortcut {
        // qmllint enable unresolved-type
        name: "mediaPrev"
        description: "Previous track"
        onPressed: root.previous()
    }

    // qmllint disable unresolved-type
    CustomShortcut {
        // qmllint enable unresolved-type
        name: "mediaNext"
        description: "Next track"
        onPressed: root.next()
    }

    // qmllint disable unresolved-type
    CustomShortcut {
        // qmllint enable unresolved-type
        name: "mediaStop"
        description: "Stop media playback"
        onPressed: root.stop()
    }

    IpcHandler {
        function getActive(prop: string): string {
            const active = root.active;
            return active ? active[prop] ?? "Invalid property" : "No active player";
        }

        function list(): string {
            return root.list.map(p => root.getIdentity(p)).join("\n");
        }

        function play(): void {
            root.play();
        }

        function pause(): void {
            root.pause();
        }

        function playPause(): void {
            root.playPause();
        }

        function previous(): void {
            root.previous();
        }

        function next(): void {
            root.next();
        }

        function stop(): void {
            root.stop();
        }

        target: "mpris"
    }
}
