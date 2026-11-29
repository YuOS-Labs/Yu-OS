# Desktop Module

The OS builds the Root-managed compositor, system login and the graphical
Agent. Quickshell and Caelestia belong to the OS-owned Desktop Shell, which
uses the common GUI Host and broker. The graphical Agent ships in `yuos-core`,
with its own libraries and XDG integration; it does not require this desktop.
There is no alternative desktop session installed by this tree.

| Path | Responsibility |
| --- | --- |
| `hyprland/`, `hyprland-yuos/` | Compositor, private Root adapter, target-native staging, and session assets |
| [`display-session/`](display-session/MODULE.md) | Desktop-only binaries (`yuos-display-host`, `yuos-display-session`, `yuos-file-manager`) |
| [`agent/`](agent/README.md) | Native Agent client and bridge; the system Agent stays in `core/` |
| [`services/yuos-applet-services/`](services/yuos-applet-services/MODULE.md) | Read-only Calendar/telemetry and existing App policy client, no desktop UI |
| `toolkit/`, `text/`, `theme/`, `time/`, `icons/`, `icons-tela/` | Shared rendering/toolkit libraries and assets for existing Apps |
| `launcher-backend/` | Retained shared App Launcher engine, not a desktop session |

Build the package using the [desktop image instructions](../docs/building-desktop.md).
Test-only Wayland protocol fixtures now live under
[`crates/yuos-display-login/test/`](../crates/yuos-display-login/test/); they
are not graphical-session backends.
