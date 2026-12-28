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
            usr/lib/yuos/bin/yuos-nearby-worker
            usr/lib/yuos/bin/yuos-nearby-radio
            usr/share/doc/yuos-core/nearby-owly.LICENSE
            usr/share/doc/yuos-core/nearby-PROVENANCE.md
            usr/share/doc/yuos-core/vendor/owlyd/PROVENANCE.md
            usr/share/doc/yuos-core/vendor/owlyd/LICENSE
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
            usr/share/keyrings/yuos-archive-keyring.gpg
            etc/apt/sources.list.d/yuos.sources
            usr/share/keyrings/yuos-apps-archive-key.asc
            etc/apt/sources.list.d/yuos-apps.sources
            etc/apt/preferences.d/yuos-apps.pref
            usr/share/keyrings/yuos-helium-archive-key.asc
            etc/apt/sources.list.d/yuos-helium.sources
            etc/apt/preferences.d/yuos-helium.pref
            usr/lib/yuos/bin/yuos-app-apt-hook
            usr/lib/yuos/bin/yuos-notification-panel
            usr/lib/yuos/app-apt-metadata.py
            usr/lib/systemd/system/yuosd.service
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
        if dpkg-deb -f "$deb" Provides Conflicts | grep -Eq '(^|[ ,])pop-launcher([ ,(]|$)' \
            || grep -Eq '^\./usr/(bin/pop-launcher|lib/pop-launcher/|local/bin/yuos-display-session|lib/yuos/bin/yuos-display-host|lib/yuos/bin/yuos-file-manager)' "$files" \
            || grep -q '/security/pam_yuos_display.so$' "$files"; then
            echo "error: Core replaces upstream Launcher or owns Desktop-only binaries" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Provides Depends | grep -Eq '(^|[ ,])(yuos-[a-z0-9-]+-v[0-9]+|yuos-agent)([ ,(]|$)'; then
            echo "error: Core advertises or depends on a retired virtual package" >&2
            exit 1
        fi
        if dpkg-deb -f "$deb" Depends Recommends | grep -Eq '(^|[ ,])(helium-bin|libnss3|libcups2|libpango-1\.0-0|libcairo2|fonts-liberation)([ ,(]|$)'; then
            echo "error: Core retains legacy browser/Chromium GUI dependencies" >&2
            exit 1
        fi
        if grep -Eq '/(yuos-browser(-worker)?|yuos-browser\.service)$' "$files"; then
            echo "error: legacy raw browser service is still packaged" >&2
            exit 1
        fi
        if grep -Fxq './etc/yuos/oauth.conf' "$files" \
            || grep -q '/usr/lib/yuos/apps/' "$files"; then
            echo "error: Core contains excluded OAuth configuration or App payloads" >&2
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
        test -z "$(dpkg-deb -f "$deb" Provides)"
        dpkg-deb -f "$deb" Depends | grep -Eq '(^|[ ,])yuos-core([ (,]|$)'
        dpkg-deb -f "$deb" Depends | grep -Eq '(^|[ ,])yuos-base([ (,]|$)'
        dpkg-deb -f "$deb" Depends | grep -Eq '(^|[ ,])fcitx5-rime([ (,]|$)'
        if dpkg-deb -f "$deb" Provides Depends | grep -Eq '(^|[ ,])yuos-[a-z0-9-]+-v[0-9]+([ ,(]|$)'; then
            echo "error: Desktop advertises or depends on a retired virtual package" >&2
            exit 1
        fi
        required=(
            usr/libexec/yuos-hyprland/Hyprland
            usr/libexec/yuos-hyprland/hyprctl
            usr/libexec/yuos-hyprland/yuos-lockscreen
            usr/bin/hyprctl
            usr/local/bin/yuos-display-session
            usr/lib/yuos/bin/yuos-display-host
            usr/lib/yuos/bin/yuos-file-manager
            "usr/lib/$(dpkg-architecture -a"$ARCH" -qDEB_HOST_MULTIARCH)/security/pam_yuos_display.so"
            usr/lib/yuos/system-desktop/bin/yuos-desktop-shell
            usr/lib/yuos/system-desktop/app.json
            usr/libexec/yuos-greeter
            usr/libexec/yuos-switch-user
            usr/lib/systemd/system/yuos-switch-user@.service
            usr/lib/systemd/system/yuos-greetd@.service
            usr/share/polkit-1/rules.d/20-yuos-switch-user.rules
            usr/share/polkit-1/rules.d/49-yuos-desktop.rules
            usr/share/dbus-1/system.d/org.yuos.desktop.locale.conf
            usr/libexec/yuos-app-launch
            usr/libexec/yuos-anr-dialog
            usr/libexec/yuos-permission-dialog
            usr/libexec/yuos-memory-guard
            usr/libexec/yuos-create-local-owner
            usr/libexec/yuos-desktop-locales
            usr/libexec/yuos-oobe
            usr/libexec/yuos_oobe_models.py
            usr/libexec/yuos_oobe_regions.py
            usr/libexec/yuos_oobe_updates.py
            usr/libexec/yuos-setup-update
            usr/lib/sysctl.d/60-yuos-desktop-responsiveness.conf
            usr/lib/systemd/system/user.slice.d/50-yuos-core-memory.conf
            usr/lib/systemd/system/user-.slice.d/50-yuos-core-memory.conf
            usr/lib/systemd/system/user@.service.d/50-yuos-core-memory.conf
            usr/lib/systemd/system/user@.service.d/50-yuos-sign-in.conf
            usr/lib/systemd/user/session.slice.d/50-yuos-core-memory.conf
            usr/lib/systemd/user/app.slice.d/50-yuos-app-limits.conf
            usr/lib/systemd/user/yuos-memory-guard.service
            usr/lib/systemd/user/dconf.service.d/50-yuos-session-slice.conf
            usr/lib/systemd/user/xdg-desktop-portal-gtk.service.d/50-yuos-session-slice.conf
            usr/lib/systemd/user/ydotool.service.d/50-yuos-session-slice.conf
            usr/lib/systemd/system/yuos-driver-online.service
            usr/lib/systemd/system/plymouth-poweroff.service.d/yuos-desktop.conf
            usr/lib/systemd/system/plymouth-reboot.service.d/yuos-desktop.conf
            usr/lib/systemd/system/plymouth-halt.service.d/yuos-desktop.conf
            usr/lib/systemd/system/plymouth-kexec.service.d/yuos-desktop.conf
            usr/lib/systemd/system.conf.d/10-yuos-shutdown.conf
            usr/lib/systemd/user.conf.d/10-yuos-shutdown.conf
            usr/lib/systemd/user/mpris-proxy.service.d/10-yuos-shutdown.conf
            usr/lib/systemd/user/yuos-input-method.service
            usr/lib/systemd/user/yuos-clipboard.service
            usr/lib/systemd/user/yuos-clipboard.path
            usr/lib/NetworkManager/dispatcher.d/70-yuos-driver-setup
            usr/lib/NetworkManager/dispatcher.d/no-wait.d/70-yuos-automatic-timezone
            usr/lib/systemd/system/yuos-automatic-timezone.service
            usr/lib/systemd/user/yuos-location-agent.service
            usr/libexec/yuos-automatic-timezone
            usr/libexec/yuos-sign-in-profile
            usr/lib/systemd/user/yuos-sign-in-profile.service
            usr/lib/systemd/user/yuos-sign-in-profile.path
            usr/share/yuos/flatpak/flathub.flatpakrepo
            usr/share/cosmic/com.yuos.Idle/v1/lock_delay
            usr/share/cosmic/com.yuos.Idle/v1/screen_off_time
            usr/share/cosmic/com.yuos.Idle/v1/suspend_on_ac_time
            usr/share/cosmic/com.yuos.Idle/v1/suspend_on_battery_time
            usr/share/yuos/oobe/greeter.qml
            usr/share/yuos/oobe/lock.qml
            usr/share/yuos/oobe/DisplaySleep.qml
            usr/share/yuos/oobe/SignIn.qml
            usr/share/yuos/oobe/SignInScene.qml
            usr/share/yuos/oobe/SignInBackground.qml
            usr/share/yuos/oobe/SignInFeed.qml
            usr/share/yuos/oobe/SignInGlass.qml
            usr/share/yuos/oobe/SignInSymbol.qml
            usr/share/yuos/oobe/I18n.qml
            usr/share/yuos/oobe/zh_CN.js
            usr/share/yuos/oobe/InputSource.qml
            usr/share/yuos/oobe/welcome.qml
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
            usr/share/applications/org.yuos.InputMethodSettings.desktop
            usr/share/icons/hicolor/scalable/apps/org.yuos.InputMethodSettings.svg
            usr/share/doc/yuos-desktop/mellow.LICENSE
            usr/share/fcitx5/themes/mellow-graphite/theme.conf
            usr/share/fcitx5/themes/mellow-graphite-dark/theme.conf
            usr/share/rime-data/default.custom.yaml
            usr/share/polkit-1/actions/org.yuos.local-desktop-setup.policy
            usr/share/polkit-1/rules.d/yuos-local-desktop-setup.rules
            usr/share/polkit-1/actions/org.yuos.setup-update.policy
            usr/share/polkit-1/rules.d/yuos-setup-update.rules
            etc/xdg/hypr/hyprland.lua
            etc/xdg/fcitx5/config
            etc/xdg/fcitx5/profile
            etc/xdg/fcitx5/conf/classicui.conf
            etc/xdg/fcitx5/conf/pinyin.conf
            etc/xdg/fcitx5/conf/waylandim.conf
            usr/share/wayland-sessions/yuos.desktop
            etc/pam.d/yuos-desktop
            etc/pam.d/yuos-desktop-lock
            etc/pam.d/yuos-desktop-lock-fingerprint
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
