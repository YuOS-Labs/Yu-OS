#!/usr/bin/env bash
set -euo pipefail

cd "${GITHUB_WORKSPACE:?GITHUB_WORKSPACE is required}"
: "${RUNNER_TEMP:?RUNNER_TEMP is required}"
: "${YUOS_PACKAGE_VERSION:?YUOS_PACKAGE_VERSION is required}"
: "${YUOS_RELEASE_SECURITY_KEYRING:?YUOS_RELEASE_SECURITY_KEYRING is required}"
component="${1:-}"
case "$component" in
    core|desktop) arch="${ARCH:?ARCH is required}" ;;
    base) arch=all ;;
    *) echo "usage: $0 {core|base|desktop}" >&2; exit 2 ;;
esac
file_version="${YUOS_PACKAGE_VERSION//:/%3a}"
deb="build/debs/yuos-${component}_${file_version}_${arch}.deb"
test -f "$deb"
test "$(dpkg-deb -f "$deb" Package)" = "yuos-$component"
test "$(dpkg-deb -f "$deb" Version)" = "$YUOS_PACKAGE_VERSION"
test "$(dpkg-deb -f "$deb" Architecture)" = "$arch"

extract="$(mktemp -d "$RUNNER_TEMP/yuos-package-check.XXXXXX")"
trap 'rm -rf -- "$extract"' EXIT
files="$extract/files"
dpkg-deb --fsys-tarfile "$deb" | tar -tf - > "$files"
required=()
case "$component" in
    core)
        required=(
            usr/local/bin/yu
            usr/local/bin/yuosd
            usr/local/bin/yuos-agentd
            usr/local/bin/yuos-extension-host
            usr/lib/yuos/bin/yuos-calendar-reader
            usr/share/doc/yuos-agent/calendar-reader.LICENSE
            usr/lib/yuos/bin/yuos-nearby-worker
            usr/lib/yuos/bin/yuos-nearby-radio
            usr/share/doc/yuos-agent/nearby-owly.LICENSE
            usr/share/doc/yuos-agent/nearby-PROVENANCE.md
            usr/share/doc/yuos-agent/vendor/owlyd/PROVENANCE.md
            usr/share/doc/yuos-agent/vendor/owlyd/LICENSE
            usr/lib/systemd/system/yuos-nearby-radio.service
            usr/share/dbus-1/system-services/io.github.t4t5.Owly.service
            usr/share/dbus-1/system.d/io.github.t4t5.Owly.conf
            usr/lib/NetworkManager/conf.d/90-yuos-nearby-unmanaged.conf
            usr/lib/systemd/network/10-yuos-nearby-awdl0.link
            usr/local/bin/yuos-gui-runner
            usr/lib/yuos/launcher/pop-launcher
            usr/lib/sysusers.d/yuos-agent.conf
            usr/local/bin/yuos-semantic
            usr/local/bin/yuos-semantic-daemon
            usr/lib/yuos/python/yuos_sdk/__init__.py
            usr/share/keyrings/yuos-apps-archive-key.asc
            etc/apt/sources.list.d/yuos-apps.sources
            usr/share/keyrings/yuos-helium-archive-key.asc
            etc/apt/sources.list.d/yuos-helium.sources
            etc/apt/preferences.d/yuos-helium.pref
            usr/lib/yuos/bin/yuos-app-apt-hook
            usr/lib/yuos/bin/yuos-notification-panel
            usr/lib/yuos/app-apt-metadata.py
            usr/lib/systemd/system/yuosd.service
            usr/lib/yuos/bin/yuos-security-floor
            usr/lib/yuos/apt/security-floor-hook
            etc/apt/apt.conf.d/50yuos-security-floor
            usr/lib/yuos/skills/yuos/SKILL.md
            usr/lib/yuos/skills/yuos/diagnostics.md
            usr/local/bin/yuos-agent-ui
            usr/local/bin/yuos-agent-bridge
            usr/local/bin/yuos-ask-launcher
            usr/lib/yuos/browser-chat-native-host
            usr/lib/systemd/user/yuos-agent-bridge.service
            usr/share/applications/com.yuos.Agent.desktop
            etc/xdg/autostart/com.yuos.AgentBridge.desktop
        )
        dpkg-deb -f "$deb" Provides | grep -qw yuos-calendar-read-v1
        dpkg-deb -f "$deb" Provides | grep -qw yuos-nearby-v1
        dpkg-deb -f "$deb" Provides | grep -qw yuos-launcher-backend-v2
        dpkg-deb -f "$deb" Provides | grep -Fq "yuos-agent (= $YUOS_PACKAGE_VERSION)"
        if dpkg-deb -f "$deb" Provides Conflicts | grep -Eq '(^|[ ,])pop-launcher([ ,(]|$)' \
            || grep -Eq '^\./usr/(bin/pop-launcher|lib/pop-launcher/|local/bin/yuos-display-session|lib/yuos/bin/yuos-display-host|lib/yuos/bin/yuos-file-manager)' "$files" \
            || grep -q '/security/pam_yuos_display.so$' "$files"; then
            echo "error: Core replaces upstream Launcher or owns Desktop-only binaries" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Provides Depends | grep -qw yuos-file-manager-v1; then
            echo "error: Core still advertises or depends on Desktop-owned yuos-file-manager-v1" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Provides | grep -qw yuos-display-session-v2; then
            echo "error: Core still advertises the incompatible display session v2" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Depends Recommends | grep -Eq '(^|[ ,])(helium-bin|libnss3|libcups2|libpango-1\.0-0|libcairo2|fonts-liberation)([ ,(]|$)'; then
            echo "error: Core retains legacy browser/Chromium GUI dependencies" >&2
            exit 1
        fi
        dpkg-deb -f "$deb" Provides | grep -qw yuos-browser-render-v1
        if grep -Eq '/(yuos-browser(-worker)?|yuos-browser\.service)$' "$files"; then
            echo "error: legacy raw browser service is still packaged" >&2
            exit 1
        fi
        if grep -Fxq './etc/yuos/oauth.conf' "$files" \
            || grep -q '/usr/lib/yuos/apps/' "$files"; then
            echo "error: Core contains excluded OAuth configuration or App payloads" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Provides Depends | grep -qw yuos-app-runtime-v1; then
            echo "error: Core still advertises or depends on retired yuos-app-runtime-v1" >&2
            exit 1
        fi
        ;;
    base)
        required=(usr/local/bin/yuos-init usr/lib/systemd/system/yuos-home-setup.service)
        if grep -Fxq './usr/local/bin/yu' "$files" \
            || grep -q '/usr/lib/yuos/apps/' "$files"; then
            echo "error: Base contains Core-owned binaries or Apps" >&2
            exit 1
        fi
        dpkg-deb -f "$deb" Depends | grep -Eq '(^|[ ,])yuos-core([ (,]|$)'
        if dpkg-deb -f "$deb" Pre-Depends Depends Recommends | grep -Eq '(^|[ ,:])yuos-(framework|agent)([ (,]|$)'; then
            echo "error: Base must depend on yuos-core, not retired yuos-framework or yuos-agent" >&2
            exit 1
        fi
        ;;
    desktop)
        dpkg-deb -f "$deb" Provides \
            | grep -Eq '(^|,)[[:space:]]*yuos-display-session-v3([[:space:]]*,|[[:space:]]*$)'
        dpkg-deb -f "$deb" Provides | grep -Fq 'yuos-file-manager-v1 (= 1)'
        if dpkg-deb -f "$deb" Depends | grep -Eq '(^|[ ,])(yuos-display-session-v2|yuos-file-manager-v1)([ ,(]|$)'; then
            echo "error: Desktop depends on an obsolete or self-owned display/file-manager interface" >&2
            exit 1
        fi
        required=(
            usr/libexec/yuos-hyprland/Hyprland
            usr/local/bin/yuos-display-session
            usr/lib/yuos/bin/yuos-display-host
            usr/lib/yuos/bin/yuos-file-manager
            "usr/lib/$(dpkg-architecture -a"$ARCH" -qDEB_HOST_MULTIARCH)/security/pam_yuos_display.so"
            usr/lib/yuos/system-desktop/bin/yuos-desktop-shell
            usr/lib/yuos/system-desktop/app.json
            usr/lib/yuos/release-security/yuos-desktop/system-desktop-tree.json
            usr/libexec/yuos-greeter
            usr/libexec/yuos-create-local-owner
            usr/libexec/yuos-desktop-locales
            usr/libexec/yuos-oobe
            usr/libexec/yuos_oobe_models.py
            usr/libexec/yuos_oobe_regions.py
            usr/libexec/yuos_oobe_updates.py
            usr/libexec/yuos-setup-update
            usr/lib/systemd/system/yuos-update-setup.service
            usr/lib/systemd/system/yuos-driver-online.service
            usr/lib/NetworkManager/dispatcher.d/70-yuos-driver-setup
            usr/share/yuos/oobe/greeter.qml
            usr/share/yuos/oobe/shell.qml
            usr/share/yuos/oobe/SetupSystemUpdate.qml
            usr/share/yuos/oobe/SetupHint.qml
            usr/share/yuos/oobe/SetupModels.qml
            usr/share/yuos/oobe/SetupWelcome.qml
            usr/share/yuos/oobe/appearance-light.png
            usr/share/yuos/oobe/appearance-dark.png
            usr/share/yuos/oobe/WorldDots.js
            usr/share/yuos/oobe/wallpaper-blurred.jpg
            usr/share/backgrounds/yuos/yuos-default.jpg
            usr/share/polkit-1/actions/org.yuos.local-desktop-setup.policy
            usr/share/polkit-1/rules.d/yuos-local-desktop-setup.rules
            usr/share/polkit-1/actions/org.yuos.setup-update.policy
            usr/share/polkit-1/rules.d/yuos-setup-update.rules
            etc/xdg/hypr/hyprland.lua
            usr/share/wayland-sessions/yuos.desktop
            etc/pam.d/yuos-desktop
            etc/greetd/yuos-desktop.toml
        )
        if grep -Eq '^\./usr/(local/bin/yuos-(agent-ui|agent-bridge|ask-launcher)|share/applications/com\.yuos\.Agent\.desktop)$' "$files"; then
            echo "error: Desktop contains payload owned by yuos-core" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Pre-Depends Depends Recommends | grep -Eq '(^|[ ,:])yuos-(framework|agent)([ (,]|$)'; then
            echo "error: Desktop must not depend on retired yuos-framework or yuos-agent" >&2
            exit 1
        fi
        ;;
esac
for path in "${required[@]}"; do
    if ! grep -Fxq "./$path" "$files"; then
        echo "error: $deb is missing $path" >&2
        exit 1
    fi
done

if [ "$component" = core ] || [ "$component" = desktop ]; then
    dpkg-deb -x "$deb" "$extract/payload"
    if [ "$component" = core ]; then
        test "$(stat -c '%a' "$extract/payload/usr/lib/yuos/skills/yuos")" = "755"
        test "$(stat -c '%a' "$extract/payload/usr/lib/yuos/skills/yuos/SKILL.md")" = "644"
    fi
    if [ "$component" = desktop ]; then
        python3 scripts/system_desktop_tree.py --stage "$extract/payload" --check
        if [ -e "$extract/payload/usr/lib/yuos/apps/desktop-shell" ]; then
            echo "error: Desktop still packages the old App shell" >&2
            exit 1
        fi
    fi
    variant="$component"
    [ "$component" = core ] && variant=agent
    python3 scripts/app_packages.py check --variant "$variant" \
        --architecture "$arch" --stage "$extract/payload" --preinstall-policy verify >/dev/null
fi

bash packaging/release-security/verify-package-manifest.sh "$deb" \
    --arch "$arch" --require-signature \
    --keyring "$YUOS_RELEASE_SECURITY_KEYRING"
