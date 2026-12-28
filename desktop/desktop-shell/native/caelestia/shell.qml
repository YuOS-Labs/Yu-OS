//@ pragma Env QS_CRASHREPORT_URL=https://github.com/caelestia-dots/shell/issues/new?template=crash.yml
//@ pragma DefaultEnv QS_NO_RELOAD_POPUP=1
//@ pragma DefaultEnv QS_DROP_EXPENSIVE_FONTS=1
//@ pragma DefaultEnv QSG_RENDER_LOOP=threaded
//@ pragma DefaultEnv QT_QUICK_FLICKABLE_WHEEL_DECELERATION=10000
// Closing a video wallpaper can hang the shell for good in NVIDIA's decoder.
//@ pragma DefaultEnv QT_GSTREAMER_DISABLE_NVCODEC=1
//@ pragma IconTheme Adwaita
//@ pragma NativeTextRendering

import QtQuick
import Quickshell
import Caelestia.Config
import qs.services
import qs.modules.agentcursor
import qs.modules.anr
import qs.modules.areapicker
import qs.modules.background
import qs.modules.drawers
import qs.modules.filepicker
import qs.modules.launchpad
import qs.modules.overview
import qs.modules.polkit
import qs.modules.review
import qs.modules.switcher
import qs.modules.textaction
import qs.modules.theme
import qs.daemons

ShellRoot {
    id: root

    settings.watchFiles: true

    Component.onCompleted: {
        // Force certain singletons to load on shell init instead of lazily
        AppLock;
        Notifs;
        Players;
        Privacy;
        Brightness;
        Ime;
        Weather.reload();
        Sounds.playStartupOnce();

        if (GlobalConfig.utilities.vpn.enabled)
            VPN;
    }

    FontLoader {
        source: Quickshell.shellPath("assets/google-sans-flex/GoogleSansFlex-VariableFont_GRAD,ROND,opsz,slnt,wdth,wght.ttf")
    }

    FontLoader {
        source: Quickshell.shellPath("assets/material-symbols/MaterialSymbolsRounded.ttf")
    }

    Binding {
        target: ShellState
        property: "shellRoot"
        value: root
    }

    // Modules
    Background {}
    Drawers {}
    NearbyPrompt {}
    MissionControl {}
    WindowSwitcher {}
    Launchpad {}
    AreaPicker {}
    FilePicker {}
    PermissionReview {
        id: review
    }
    PolkitPrompt {
        id: password
    }
    AppNotResponding {}
    AgentCursor {
        onCanvasEvent: data => canvas.handleEvent(data)
    }
    AgentCanvas {
        id: canvas

        paused: review.reviews.length > 0 || password.active
    }
    TextAction {}
    ThemeReveal {}

    // Daemons
    Shortcuts {}
    BatteryMonitor {}
    GameMode {}
    IdleInhibit {}
    IdleMonitors {}
    LockFeed {}
}
