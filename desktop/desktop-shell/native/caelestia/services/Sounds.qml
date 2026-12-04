pragma Singleton

import QtQuick
import Quickshell
import Caelestia.State

Singleton {
    id: root

    readonly property string dir: "/usr/share/yuos/sounds"
    property double lastVolumeMs: 0

    function play(name: string, gain = 0.82): void {
        if (!name)
            return;
        if (name === "notification" && PersistentState.doNotDisturb)
            return;
        if (name === "volume") {
            const now = Date.now();
            if (now - lastVolumeMs < 60)
                return;
            lastVolumeMs = now;
        }
        Quickshell.execDetached([
            "/bin/sh", "-c",
            "[ -e \"${XDG_CONFIG_HOME:-$HOME/.config}/yuos/sounds-off\" ] || exec /usr/bin/pw-play --media-role Notification --volume \"$0\" \"$1\"",
            String(gain), `${dir}/${name}.wav`
        ]);
    }

    function playStartupOnce(): void {
        Quickshell.execDetached([
            "/bin/sh", "-c",
            "flag=\"${XDG_RUNTIME_DIR:-/tmp}/yuos-startup-sound\"; [ -e \"$flag\" ] && exit 0; [ -e \"${XDG_CONFIG_HOME:-$HOME/.config}/yuos/startup-sound-off\" ] && exit 0; : > \"$flag\"; sleep 0.6; /usr/bin/wpctl set-volume @DEFAULT_AUDIO_SINK@ 30% 2>/dev/null || true; exec /usr/bin/pw-play --media-role Notification --volume 0.65 /usr/share/yuos/sounds/startup.wav"
        ]);
    }
}
