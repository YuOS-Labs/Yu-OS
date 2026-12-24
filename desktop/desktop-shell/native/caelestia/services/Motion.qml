pragma Singleton

import QtQuick
import Quickshell
import Caelestia.Config

Singleton {
    // Reduce motion in Settings sets this to 0.
    readonly property real scale: GlobalConfig.appearance.anim.durations.scale
    readonly property bool reduced: scale <= 0

    function ms(duration: real): int {
        return Math.round(duration * scale);
    }
}
