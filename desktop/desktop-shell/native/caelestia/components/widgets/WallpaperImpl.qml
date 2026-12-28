import QtQuick
import QtMultimedia
import Caelestia
import Caelestia.Config
import Caelestia.Multimedia
import Caelestia.Shaders
import Caelestia.State
import qs.services

Item {
    id: root

    // A new picture makes an entrance. Another desktop only fades to the picture it has.
    property bool entrance: false
    property int desktop: -1
    required property string display
    readonly property int workspace: Wallpapers.workspaceOn(display)
    readonly property transitionShader shader: {
        CUtils.dependency(Config.background.wallpaperTransition);
        if (!entrance)
            return Shaders.crossfade;
        let transition = CUtils.enumToString(Config.background, "wallpaperTransition");
        if (!transition)
            return Shaders.crossfade;

        transition = transition[0].toLowerCase() + transition.slice(1);
        return Shaders[transition] ?? Shaders.crossfade;
    }

    property string source: Wallpapers.showPreview ? Wallpapers.previewPath : Wallpapers.pictureOn(display, workspace)
    readonly property bool ready: live.ready
    property bool audible
    property ShaderEffectSource currentCapture: capture1
    property real transitionProgress: 1

    onSourceChanged: {
        transitionAnim.stop();

        if (transitionProgress < 1) {
            currentCapture = currentCapture === capture1 ? capture2 : capture1;
            currentCapture.sourceItem = transition;
        } else {
            currentCapture.sourceItem = live;
        }

        currentCapture.visible = true;
        currentCapture.scheduleUpdate();
    }

    Component.onCompleted: {
        live.source = source;
        desktop = workspace;
    }

    function changeFrom(capture: ShaderEffectSource): void {
        capture.visible = false;
        transition.from = capture;
        entrance = workspace === desktop;
        desktop = workspace;
        transitionProgress = 0;
        live.source = source;
        if (live.ready)
            transitionAnim.start();
    }

    NumberAnimation on transitionProgress {
        id: transitionAnim

        running: false
        duration: Motion.ms(root.entrance ? 900 : 480)
        easing.type: Easing.InOutCubic
        to: 1
    }

    ShaderEffectSource {
        id: capture1

        anchors.fill: parent
        live: false
        visible: false

        onScheduledUpdateCompleted: root.changeFrom(this)
    }

    ShaderEffectSource {
        id: capture2

        anchors.fill: parent
        live: false
        visible: false

        onScheduledUpdateCompleted: root.changeFrom(this)
    }

    Item {
        id: live

        property string source
        readonly property bool isVideo: Wallpapers.isVideo(source)
        readonly property bool ready: isVideo ? (videoLoader.item?.ready ?? false) : visual.ready
        readonly property var clip: isVideo ? (Wallpapers.videoClips[source] ?? null) : null

        anchors.fill: parent
        layer.enabled: true

        onReadyChanged: {
            if (ready && source === root.source)
                transitionAnim.start();
        }

        Visual {
            id: visual

            anchors.fill: parent
            visible: !live.isVideo
            source: live.isVideo ? "" : live.source
            playing: PersistentState.wallpaperPlaying
            animate: false
        }

        Loader {
            id: videoLoader

            anchors.fill: parent
            active: live.isVideo
            sourceComponent: Item {
                readonly property bool ready: player.mediaStatus === MediaPlayer.LoadedMedia
                    || player.mediaStatus === MediaPlayer.BufferingMedia
                    || player.mediaStatus === MediaPlayer.BufferedMedia

                Connections {
                    target: live
                    function onClipChanged(): void {
                        player.syncPlayback();
                    }
                }

                VideoOutput {
                    id: videoOutput

                    anchors.fill: parent
                    fillMode: VideoOutput.PreserveAspectCrop
                    endOfStreamPolicy: VideoOutput.KeepLastFrame
                }

                AudioOutput {
                    id: audioOut

                    muted: !(root.audible && Wallpapers.videoSound)
                }

                MediaPlayer {
                    id: player

                    readonly property bool active: PersistentState.wallpaperPlaying
                    property double lastSeekAt: 0

                    function seekStart(): void {
                        if (!live.clip)
                            return;
                        const now = Date.now();
                        if (now - lastSeekAt < 120)
                            return;
                        lastSeekAt = now;
                        setPosition(Math.max(0, Math.round(live.clip[0] * 1000)));
                    }

                    function syncPlayback(): void {
                        seekStart();
                        if (active)
                            play();
                        else
                            pause();
                    }

                    source: live.source.startsWith("file://")
                        ? live.source
                        : "file://" + live.source.split("/").map(encodeURIComponent).join("/")
                    loops: MediaPlayer.Infinite
                    videoOutput: videoOutput
                    audioOutput: root.audible && Wallpapers.videoSound ? audioOut : null

                    onActiveChanged: active ? play() : pause()
                    onMediaStatusChanged: {
                        if (mediaStatus === MediaPlayer.LoadedMedia)
                            syncPlayback();
                    }
                    onPositionChanged: pos => {
                        if (!live.clip)
                            return;
                        const startMs = Math.max(0, Math.round(live.clip[0] * 1000));
                        const endMs = Math.round(live.clip[1] * 1000);
                        const limitMs = duration > 120 ? Math.min(endMs, duration - 60) : endMs;
                        if (pos >= limitMs || (startMs > 50 && pos + 150 < startMs))
                            seekStart();
                    }
                }
            }
        }
    }

    ShaderEffect {
        id: transition

        property Item from
        property Item to: live
        property real progress: root.transitionProgress

        anchors.fill: parent
        visible: root.transitionProgress < 1
        fragmentShader: root.shader.url
    }
}
