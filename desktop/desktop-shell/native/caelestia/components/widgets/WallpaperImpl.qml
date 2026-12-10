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

    readonly property transitionShader shader: {
        CUtils.dependency(Config.background.wallpaperTransition);
        let transition = CUtils.enumToString(Config.background, "wallpaperTransition");
        if (!transition)
            return Shaders.crossfade;

        transition = transition[0].toLowerCase() + transition.slice(1);
        return Shaders[transition] ?? Shaders.crossfade;
    }

    property string source: Wallpapers.current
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

    Component.onCompleted: live.source = source

    NumberAnimation on transitionProgress {
        id: transitionAnim

        running: false
        duration: root.shader.duration * Tokens.anim.durations.scale
        easing: root.shader.easing
        to: 1
    }

    ShaderEffectSource {
        id: capture1

        anchors.fill: parent
        live: false
        visible: false

        onScheduledUpdateCompleted: {
            visible = false;
            transition.from = this;
            root.transitionProgress = 0;
            live.source = root.source;
            if (live.ready)
                transitionAnim.start();
        }
    }

    ShaderEffectSource {
        id: capture2

        anchors.fill: parent
        live: false
        visible: false

        onScheduledUpdateCompleted: {
            visible = false;
            transition.from = this;
            root.transitionProgress = 0;
            live.source = root.source;
            if (live.ready)
                transitionAnim.start();
        }
    }

    Item {
        id: live

        property string source
        readonly property bool isVideo: /\.(mp4|webm|mkv|mov|avi)$/i.test(source)
        readonly property bool ready: isVideo ? player.ready : visual.ready
        readonly property var clip: isVideo ? Wallpapers.videoClips[source] ?? null : null

        anchors.fill: parent
        layer.enabled: true

        onReadyChanged: {
            if (ready && source === root.source)
                transitionAnim.start();
        }
        onClipChanged: player.restart()

        Visual {
            id: visual

            anchors.fill: parent
            visible: !live.isVideo
            source: live.isVideo ? "" : live.source
            playing: PersistentState.wallpaperPlaying
            animate: false
        }

        VideoOutput {
            id: videoOutput

            anchors.fill: parent
            visible: live.isVideo
            fillMode: VideoOutput.PreserveAspectCrop
        }

        MediaPlayer {
            id: player

            readonly property bool ready: mediaStatus === MediaPlayer.LoadedMedia || mediaStatus === MediaPlayer.BufferingMedia || mediaStatus === MediaPlayer.BufferedMedia
            readonly property bool active: live.isVideo && PersistentState.wallpaperPlaying

            function restart(): void {
                if (live.clip)
                    setPosition(live.clip[0] * 1000);
                active ? play() : pause();
            }

            source: live.isVideo ? "file://" + encodeURI(live.source) : ""
            loops: MediaPlayer.Infinite
            videoOutput: videoOutput
            audioOutput: AudioOutput {
                muted: !(root.audible && Wallpapers.videoSound)
            }

            onActiveChanged: active ? play() : pause()
            onMediaStatusChanged: {
                if (mediaStatus === MediaPlayer.LoadedMedia)
                    restart();
            }
            onPositionChanged: {
                if (live.clip && (position >= live.clip[1] * 1000 || position < live.clip[0] * 1000 - 500))
                    setPosition(live.clip[0] * 1000);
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
