#!/usr/bin/env bash
set -euo pipefail

project="${1:?source checkout required}"
stage="${2:?package staging path required}"
work="${3:?build directory required}"
cache_root="${YUOS_DESKTOP_BUILD_CACHE:-${4:-$work/cache}}"
jobs="${CMAKE_BUILD_PARALLEL_LEVEL:-$(nproc)}"
install -d "$cache_root"

read -r desktop_input_hash compositor_hash shell_bin_hash < <(python3 - "$project" <<'PY'
import hashlib
from pathlib import Path
import sys

root = Path(sys.argv[1])

def hash_paths(paths, exclude_prefixes=()):
    digest = hashlib.sha256()
    for rel in paths:
        target = root / rel
        if target.is_file():
            digest.update(b"F:" + rel.encode() + b"\0" + target.read_bytes() + b"\0")
        elif target.is_dir():
            for item in sorted(target.rglob("*")):
                if any(part == "target" for part in item.relative_to(target).parts):
                    continue
                rel_item = item.relative_to(root).as_posix()
                if any(rel_item == p or rel_item.startswith(p + "/") for p in exclude_prefixes):
                    continue
                if item.is_symlink():
                    digest.update(b"L:" + rel_item.encode() + b"\0" + item.readlink().as_posix().encode() + b"\0")
                elif item.is_file():
                    digest.update(b"F:" + rel_item.encode() + b"\0")
                    with item.open("rb") as stream:
                        while chunk := stream.read(262144):
                            digest.update(chunk)
                    digest.update(b"\0")
    return digest.hexdigest()

desktop_hash = hash_paths([
    "Cargo.toml",
    "Cargo.lock",
    "LICENSE",
    "desktop",
    "rootfs/features/desktop/overlay",
    "crates/yuos-compositor",
    "crates/yuos-display-control",
    "crates/yuos-display-login",
    "crates/yuos-display-registry",
    "crates/yuos-remote-desktop",
    "packaging/deb/yuos-base/hardware",
    "assets/brand",
])
compositor_hash = hash_paths(
    [
        "Cargo.toml",
        "Cargo.lock",
        "desktop/hyprland",
        "desktop/hyprland-yuos",
        "crates/yuos-compositor",
        "crates/yuos-display-control",
    ],
    exclude_prefixes=("desktop/hyprland-yuos/session",),
)
shell_bin_hash = hash_paths(
    [
        "desktop/desktop-shell/native",
        "desktop/desktop-shell/upstream.lock.json",
    ],
    exclude_prefixes=("desktop/desktop-shell/native/caelestia",),
)
print(desktop_hash, compositor_hash, shell_bin_hash)
PY
)
cached_stage="$cache_root/staged-package"
cached_stamp="$cache_root/staged-package.stamp"
cached_compositor_stamp="$cache_root/compositor.stamp"
cached_shell_stamp="$cache_root/shell-bin.stamp"
cached_deps="$cache_root/runtime-depends"
native="$stage/usr/libexec/yuos-hyprland"
shell_root="$stage/usr/lib/yuos/system-desktop"
pam_multiarch="$(dpkg-architecture -qDEB_HOST_MULTIARCH)"

if [[ -d "$cached_stage" && -s "$cached_deps" \
    && -x "$cached_stage/usr/libexec/yuos-hyprland/Hyprland" \
    && -x "$cached_stage/usr/libexec/yuos-hyprland/hyprctl" \
    && -x "$cached_stage/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell" \
    && -f "$cached_compositor_stamp" && "$(cat "$cached_compositor_stamp")" == "$compositor_hash" \
    && -f "$cached_shell_stamp" && "$(cat "$cached_shell_stamp")" == "$shell_bin_hash" ]]; then
    echo "  :: reusing cached desktop binaries and refreshing session overlay ($desktop_input_hash)"
    cp -a "$cached_stage/." "$stage/"
    (umask 022; cp -a --no-preserve=mode,ownership "$project/rootfs/features/desktop/overlay/." "$stage/")
    # An older cache still has these.
    rm -rf "$stage/usr/lib/yuos/release-security" "$stage/etc/polkit-1" \
        "$stage/usr/share/polkit-1/rules.d/yuos-settings.rules"
    export CARGO_HOME="$cache_root/cargo-home"
    export RUSTUP_HOME="$cache_root/rustup"
    export PATH="$CARGO_HOME/bin:/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
    export CARGO_TARGET_DIR="$cache_root/cargo"
    install -d "$CARGO_HOME" "$RUSTUP_HOME" "$CARGO_TARGET_DIR"
    if ! rustup toolchain list 2>/dev/null | grep -q '^stable'; then
        rustup toolchain install stable --profile minimal
    fi
    cargo +stable build --manifest-path "$project/Cargo.toml" --locked --release \
        -p yuos-display-session -p yuos-display-login -p yuos-remote-desktop
    install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-display-host" \
        "$stage/usr/lib/yuos/bin/yuos-display-host"
    install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-display-session" \
        "$stage/usr/local/bin/yuos-display-session"
    install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-file-manager" \
        "$stage/usr/lib/yuos/bin/yuos-file-manager"
    install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-remote-desktop" \
        "$stage/usr/lib/yuos/bin/yuos-remote-desktop"
    ln -sf /usr/lib/yuos/bin/yuos-remote-desktop "$stage/usr/local/bin/yuos-remote-desktop"
    install -Dm0644 "$CARGO_TARGET_DIR/release/libpam_yuos_display.so" \
        "$stage/usr/lib/$pam_multiarch/security/pam_yuos_display.so"
    for xkblib in "/usr/lib/$pam_multiarch"/libxkbcommon.so.0* \
                  "/usr/lib/$pam_multiarch"/libxkbcommon-x11.so.0* \
                  "/usr/lib/$pam_multiarch"/libxkbregistry.so.0*; do
        [ -e "$xkblib" ] && cp -a "$xkblib" "$native/lib/"
    done
    install -d "$stage/usr/bin"
    ln -sf /usr/libexec/yuos-hyprland/hyprctl "$stage/usr/bin/hyprctl"
    patchelf --set-rpath '$ORIGIN/lib' "$native/Hyprland"
    patchelf --set-rpath '$ORIGIN/lib' "$native/hyprctl"
    find "$native/lib" -type f -name '*.so.*' -exec patchelf --set-rpath '$ORIGIN' {} +
    qt_lib="$shell_root/resources/usr/share/yuos-desktop-shell/qt/lib"
    for xkbname in libxkbcommon.so.0 libxkbcommon-x11.so.0; do
        if [ -e "/usr/lib/$pam_multiarch/$xkbname" ]; then
            install -m0644 "$(readlink -f "/usr/lib/$pam_multiarch/$xkbname")" "$qt_lib/$xkbname"
            patchelf --set-rpath '$ORIGIN' "$qt_lib/$xkbname"
        fi
    done
    session="$project/desktop/hyprland-yuos/session"
    install -Dm0644 "$session/yuos.desktop" "$stage/usr/share/wayland-sessions/yuos.desktop"
    install -Dm0644 "$session/hyprland.lua" "$stage/etc/xdg/hypr/hyprland.lua"
    install -Dm0644 "$session/greetd.toml" "$stage/etc/greetd/yuos-desktop.toml"
    install -Dm0644 "$session/greetd.conf" "$stage/usr/lib/systemd/system/greetd.service.d/yuos-desktop.conf"
    install -Dm0644 "$session/yuos-remote-desktop.service" "$stage/usr/lib/systemd/system/yuos-remote-desktop.service"
    install -d "$stage/usr/lib/systemd/system/multi-user.target.wants"
    ln -sf ../yuos-remote-desktop.service "$stage/usr/lib/systemd/system/multi-user.target.wants/"
    install -Dm0644 "$session/72-yuos-remote-seat.rules" "$stage/usr/lib/udev/rules.d/72-yuos-remote-seat.rules"
    install -Dm0644 "$session/yuos-remote-desktop-vkms.conf" "$stage/usr/lib/modprobe.d/yuos-remote-desktop-vkms.conf"
    install -Dm0644 "$session/50-yuos-core-top-user-slice.conf" \
        "$stage/usr/lib/systemd/system/user.slice.d/50-yuos-core-memory.conf"
    install -Dm0644 "$session/50-yuos-core-user-slice.conf" \
        "$stage/usr/lib/systemd/system/user-.slice.d/50-yuos-core-memory.conf"
    install -Dm0644 "$session/50-yuos-core-user-service.conf" \
        "$stage/usr/lib/systemd/system/user@.service.d/50-yuos-core-memory.conf"
    install -Dm0644 "$session/50-yuos-sign-in-user-service.conf" \
        "$stage/usr/lib/systemd/system/user@.service.d/50-yuos-sign-in.conf"
    install -Dm0644 "$session/50-yuos-user-session-slice.conf" \
        "$stage/usr/lib/systemd/user/session.slice.d/50-yuos-core-memory.conf"
    rm -rf "$stage/usr/lib/systemd/system-generators" "$stage/usr/lib/systemd/user-generators"
    install -Dm0644 "$session/50-yuos-user-app-slice.conf" \
        "$stage/usr/lib/systemd/user/app.slice.d/50-yuos-app-limits.conf"
    for svc in dconf.service xdg-desktop-portal-gtk.service ydotool.service; do
        install -Dm0644 "$session/50-yuos-session-slice-service.conf" \
            "$stage/usr/lib/systemd/user/${svc}.d/50-yuos-session-slice.conf"
    done
    install -Dm0644 "$session/yuos-memory-guard.service" \
        "$stage/usr/lib/systemd/user/yuos-memory-guard.service"
    /usr/bin/cc -O2 -Wall -Wextra "$session/yuos-memory-guard.c" -o "$work/yuos-memory-guard"
    strip "$work/yuos-memory-guard"
    install -Dm0755 "$work/yuos-memory-guard" "$stage/usr/libexec/yuos-memory-guard"
    install -Dm0644 "$session/yuos-desktop-session.target" "$stage/usr/lib/systemd/user/yuos-desktop-session.target"
    install -Dm0644 "$session/yuos-files-desktop.service" "$stage/usr/lib/systemd/user/yuos-files-desktop.service"
    install -Dm0644 "$session/yuos-user-dirs.service" "$stage/usr/lib/systemd/user/yuos-user-dirs.service"
    install -Dm0644 "$session/user-dirs.defaults" "$stage/usr/share/yuos/xdg/user-dirs.defaults"
    install -Dm0644 "$session/yuos-screen-reader.service" "$stage/usr/lib/systemd/user/yuos-screen-reader.service"
    install -Dm0644 "$session/yuos-input-method.service" "$stage/usr/lib/systemd/user/yuos-input-method.service"
    install -Dm0644 "$session/yuos-clipboard.service" "$stage/usr/lib/systemd/user/yuos-clipboard.service"
    install -Dm0644 "$session/yuos-clipboard.path" "$stage/usr/lib/systemd/user/yuos-clipboard.path"
    install -Dm0644 "$session/yuos-file-portal.service" "$stage/usr/lib/systemd/user/yuos-file-portal.service"
    install -Dm0644 "$session/yuos-desktop.pam" "$stage/etc/pam.d/yuos-desktop"
    install -Dm0644 "$session/desktop-session.env" "$stage/usr/share/yuos/desktop-session.env"
    install -Dm0644 "$session/hyprland-portals.conf" "$stage/usr/share/xdg-desktop-portal/hyprland-portals.conf"
    install -Dm0644 "$session/yuos.portal" "$stage/usr/share/xdg-desktop-portal/portals/yuos.portal"
    install -Dm0644 "$session/flathub.flatpakrepo" "$stage/usr/share/yuos/flatpak/flathub.flatpakrepo"
    install -Dm0644 "$session/org.freedesktop.impl.portal.desktop.yuos.service" \
        "$stage/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.yuos.service"
    install -Dm0755 "$session/yuos-file-portal" "$stage/usr/libexec/yuos-file-portal"
    install -Dm0644 "$session/50-yuos-audio.conf" "$stage/usr/share/wireplumber/wireplumber.conf.d/50-yuos-audio.conf"
    install -Dm0755 "$session/yuos-open-browser" "$stage/usr/local/bin/yuos-open-browser"
    install -Dm0644 "$session/helium.desktop" "$stage/usr/local/share/applications/helium.desktop"
    install -Dm0755 "$session/yuos-greeter" "$stage/usr/libexec/yuos-greeter"
    install -Dm0755 "$session/yuos-lockscreen" "$native/yuos-lockscreen"
    install -Dm0644 "$session/yuos-desktop-lock.pam" "$stage/etc/pam.d/yuos-desktop-lock"
    install -Dm0644 "$session/yuos-desktop-lock-fingerprint.pam" "$stage/etc/pam.d/yuos-desktop-lock-fingerprint"
    install -Dm0755 "$session/yuos-sign-in-profile" "$stage/usr/libexec/yuos-sign-in-profile"
    for unit in yuos-sign-in-profile.service yuos-sign-in-profile.path; do
        install -Dm0644 "$session/$unit" "$stage/usr/lib/systemd/user/$unit"
    done
    install -Dm0755 "$session/yuos-switch-user" "$stage/usr/libexec/yuos-switch-user"
    install -Dm0644 "$session/yuos-switch-user.conf" "$stage/usr/lib/tmpfiles.d/yuos-switch-user.conf"
    for unit in yuos-switch-user@.service yuos-greetd@.service; do
        install -Dm0644 "$session/$unit" "$stage/usr/lib/systemd/system/$unit"
    done
    install -Dm0755 "$session/yuos-desktop-login" "$stage/usr/libexec/yuos-desktop-login"
    install -Dm0755 "$session/yuos-create-local-owner" "$stage/usr/libexec/yuos-create-local-owner"
    install -Dm0755 "$session/yuos-desktop-locales" "$stage/usr/libexec/yuos-desktop-locales"
    install -Dm0755 "$session/yuos-desktop-reviews" "$stage/usr/libexec/yuos-desktop-reviews"
    install -Dm0755 "$session/yuos-oobe" "$stage/usr/libexec/yuos-oobe"
    for module in models regions updates; do
        install -Dm0644 "$session/yuos_oobe_${module}.py" "$stage/usr/libexec/yuos_oobe_${module}.py"
    done
    for file in "$session"/oobe/*; do
        install -Dm0644 "$file" "$stage/usr/share/yuos/oobe/${file##*/}"
    done
    for file in "$project"/assets/brand/avatars/*.png; do
        install -Dm0644 "$file" "$stage/usr/share/yuos/avatars/${file##*/}"
    done
    for file in "$project"/assets/brand/sounds/*.wav; do
        install -Dm0644 "$file" "$stage/usr/share/yuos/sounds/${file##*/}"
    done
    for wall in yuos-default.jpg yuos-daylight.jpg yuos-sage.jpg yuos-sand.jpg yuos-silk.jpg yuos-midnight.jpg; do
        install -Dm0644 "$project/assets/brand/wallpaper/$wall" "$stage/usr/share/backgrounds/yuos/$wall"
    done
    install -Dm0644 "$session/background-default" "$stage/usr/share/cosmic/com.yuos.Background/v1/all"
    for file in "$session"/idle-defaults/*; do
        install -Dm0644 "$file" "$stage/usr/share/cosmic/com.yuos.Idle/v1/${file##*/}"
    done
    install -Dm0644 "$project/assets/brand/wallpaper/yuos-default-blurred.jpg" "$stage/usr/share/yuos/oobe/wallpaper-blurred.jpg"
    for name in yuos-app-launch yuos-anr-dialog yuos-permission-dialog yuos-system-settings yuos-updates yuos-setup-update yuos-error-notify yuos-bug-report; do
        install -Dm0755 "$session/$name" "$stage/usr/libexec/$name"
    done
    install -Dm0644 "$session/org.yuos.desktop.settings.policy" \
        "$stage/usr/share/polkit-1/actions/org.yuos.desktop.settings.policy"
    install -Dm0644 "$session/org.yuos.setup-update.policy" \
        "$stage/usr/share/polkit-1/actions/org.yuos.setup-update.policy"
    install -Dm0644 "$session/20-yuos-switch-user.rules" \
        "$stage/usr/share/polkit-1/rules.d/20-yuos-switch-user.rules"
    install -Dm0644 "$session/49-yuos-desktop.rules" \
        "$stage/usr/share/polkit-1/rules.d/49-yuos-desktop.rules"
    install -Dm0644 "$session/org.yuos.desktop.locale.conf" \
        "$stage/usr/share/dbus-1/system.d/org.yuos.desktop.locale.conf"
    install -Dm0644 "$session/yuos-setup-update.rules" \
        "$stage/usr/share/polkit-1/rules.d/yuos-setup-update.rules"
    install -Dm0755 "$session/70-yuos-driver-setup" "$stage/usr/lib/NetworkManager/dispatcher.d/70-yuos-driver-setup"
    install -Dm0644 "$project/desktop/desktop-shell/apps/desktop-shell/app.json" "$shell_root/app.json"
    caelestia_src="$project/desktop/desktop-shell/native/caelestia"
    caelestia_dst="$shell_root/resources/usr/share/yuos-desktop-shell"
    for dir in assets components daemons modules services utils; do
        cp -a "$caelestia_src/$dir" "$caelestia_dst/"
    done
    cp -a "$caelestia_src/shell.qml" "$caelestia_dst/shell.qml"
else

export CARGO_HOME="$cache_root/cargo-home"
export RUSTUP_HOME="$cache_root/rustup"
export PATH="$CARGO_HOME/bin:/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
export CARGO_TARGET_DIR="$cache_root/cargo"
install -d "$CARGO_HOME" "$RUSTUP_HOME" "$CARGO_TARGET_DIR"
if ! rustup toolchain list 2>/dev/null | grep -q '^stable'; then
    rustup toolchain install stable --profile minimal
fi

cargo +stable build --manifest-path "$project/Cargo.toml" --locked --release \
    -p yuos-compositor -p yuos-display-session -p yuos-display-login -p yuos-remote-desktop
install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-display-host" \
    "$stage/usr/lib/yuos/bin/yuos-display-host"
install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-display-session" \
    "$stage/usr/local/bin/yuos-display-session"
install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-file-manager" \
    "$stage/usr/lib/yuos/bin/yuos-file-manager"
install -Dm0755 "$CARGO_TARGET_DIR/release/yuos-remote-desktop" \
    "$stage/usr/lib/yuos/bin/yuos-remote-desktop"
ln -sf /usr/lib/yuos/bin/yuos-remote-desktop "$stage/usr/local/bin/yuos-remote-desktop"
install -Dm0644 "$CARGO_TARGET_DIR/release/libpam_yuos_display.so" \
    "$stage/usr/lib/$pam_multiarch/security/pam_yuos_display.so"

source_adapter="$project/desktop/hyprland-yuos"
compiler="$(python3 "$source_adapter/build-toolchain.py" "$cache_root")"
export CC="$compiler/bin/gcc" CXX="$compiler/bin/g++"
export LD_LIBRARY_PATH="$compiler/lib64:$compiler/lib"
toolchain="$("$CXX" -dumpfullversion)"
dependencies="$cache_root/deps-gcc-$toolchain"
cmake_build="$cache_root/compositor-gcc-$toolchain"
cp -a "$project/desktop/hyprland" "$source_adapter" "$work/"
python3 "$source_adapter/build-dependencies.py" --cache "$dependencies" --jobs "$jobs"
prefix="$dependencies/prefix"
export PATH="$prefix/bin:$PATH"
export CMAKE_PREFIX_PATH="$prefix"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig:$prefix/share/pkgconfig"
cmake_fresh=()
if [[ ! -f "$cmake_build/CMakeCache.txt" ]]; then
    cmake_fresh=(--fresh)
fi
cmake "${cmake_fresh[@]}" -S "$work/hyprland" -B "$cmake_build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr \
    -DPKG_CONFIG_EXECUTABLE=/usr/bin/env \
    '-DPKG_CONFIG_ARGN=-u;PKG_CONFIG_ALLOW_SYSTEM_LIBS;/usr/bin/pkg-config' \
    "-DYUOS_COMPOSITOR_LIBRARY=$CARGO_TARGET_DIR/release/libyuos_compositor.a" \
    -DNO_UWSM=ON -DBUILD_TESTING=OFF
cmake --build "$cmake_build" --parallel "$jobs" --target Hyprland hyprctl

install -Dm0755 "$cmake_build/Hyprland" "$native/Hyprland"
install -Dm0755 "$cmake_build/hyprctl/hyprctl" "$native/hyprctl"
install -d "$stage/usr/bin"
ln -sf /usr/libexec/yuos-hyprland/hyprctl "$stage/usr/bin/hyprctl"
install -d "$native/lib"
cp -a "$prefix"/lib/*.so.* "$native/lib/"
for xkblib in "/usr/lib/$pam_multiarch"/libxkbcommon.so.0* \
              "/usr/lib/$pam_multiarch"/libxkbcommon-x11.so.0* \
              "/usr/lib/$pam_multiarch"/libxkbregistry.so.0*; do
    [ -e "$xkblib" ] && cp -a "$xkblib" "$native/lib/"
done
# Use the same newer C++ runtime as the build, private to the compositor.
for library in libstdc++.so.6 libgcc_s.so.1; do
    file="$("$CXX" "-print-file-name=$library")"
    test "${file#"$compiler/"}" != "$file"
    install -m0644 "$file" "$native/lib/$library"
done
unset LD_LIBRARY_PATH
patchelf --set-rpath '$ORIGIN/lib' "$native/Hyprland"
patchelf --set-rpath '$ORIGIN/lib' "$native/hyprctl"
find "$native/lib" -type f -name '*.so.*' -exec patchelf --set-rpath '$ORIGIN' {} +
if find "$native/lib" -xtype l -print -quit | grep -q .; then
    echo "error: staged Hyprland has a broken shared-library link" >&2
    exit 1
fi

share="$stage/usr/share/yuos-hyprland"
install -d "$share"
cp -a "$prefix/share/libinput" "$share/libinput"
hardware="$project/packaging/deb/yuos-base/hardware"
install -m0644 "$hardware/99-yuos-hardware.quirks" "$share/libinput/"
license="$stage/usr/share/doc/yuos-desktop"
install -Dm0644 "$hardware/omarchy.LICENSE" "$license/omarchy-hardware.LICENSE"
install -Dm0644 "$work/hyprland/LICENSE" "$license/hyprland/LICENSE"
install -Dm0644 "$work/hyprland/subprojects/udis86/LICENSE" "$license/hyprland/LICENSE-udis86"
sed -n '/^\/\/ Copyright/,/^\/\/ THE POSSIBILITY/s|^// \{0,1\}||p' "$source_adapter/MacScroll.hpp" > "$license/hyprland/LICENSE-webkit"
install -Dm0644 /usr/share/common-licenses/GPL-3 "$license/hyprland/LICENSE-yuos-authority"
install -Dm0644 "$work/hyprland-yuos/dependencies.lock.json" "$license/hyprland/sources.json"
install -Dm0644 "$source_adapter/toolchain.lock.json" "$license/hyprland/gcc/sources.json"
install -m0644 "$compiler/yuos-notices/"* "$license/hyprland/gcc/"
for source in "$dependencies"/sources/*; do
    while IFS= read -r -d '' notice; do
        install -Dm0644 "$notice" "$license/hyprland/${source##*/}/${notice##*/}"
    done < <(find "$source" -maxdepth 1 -type f \
        \( -iname 'license*' -o -iname 'copying*' -o -iname 'copyright*' \) -print0)
done
install -Dm0644 "$dependencies/sources/lua-5.5.1/doc/readme.html" "$license/hyprland/lua/LICENSE.html"

session="$work/hyprland-yuos/session"
install -Dm0644 "$session/yuos.desktop" "$stage/usr/share/wayland-sessions/yuos.desktop"
install -Dm0644 "$session/hyprland.lua" "$stage/etc/xdg/hypr/hyprland.lua"
install -Dm0644 "$session/yuos-desktop-session.target" "$stage/usr/lib/systemd/user/yuos-desktop-session.target"
install -Dm0644 "$session/yuos-files-desktop.service" "$stage/usr/lib/systemd/user/yuos-files-desktop.service"
install -Dm0644 "$session/yuos-user-dirs.service" "$stage/usr/lib/systemd/user/yuos-user-dirs.service"
install -Dm0644 "$session/user-dirs.defaults" "$stage/usr/share/yuos/xdg/user-dirs.defaults"
install -Dm0644 "$session/yuos-screen-reader.service" "$stage/usr/lib/systemd/user/yuos-screen-reader.service"
install -Dm0644 "$session/yuos-input-method.service" "$stage/usr/lib/systemd/user/yuos-input-method.service"
install -Dm0644 "$session/yuos-clipboard.service" "$stage/usr/lib/systemd/user/yuos-clipboard.service"
install -Dm0644 "$session/yuos-clipboard.path" "$stage/usr/lib/systemd/user/yuos-clipboard.path"
install -Dm0644 "$session/yuos-file-portal.service" "$stage/usr/lib/systemd/user/yuos-file-portal.service"
install -Dm0644 "$session/yuos-desktop.pam" "$stage/etc/pam.d/yuos-desktop"
install -Dm0644 "$session/desktop-session.env" "$stage/usr/share/yuos/desktop-session.env"
install -Dm0755 "$session/yuos-greeter" "$stage/usr/libexec/yuos-greeter"
install -Dm0755 "$session/yuos-lockscreen" "$native/yuos-lockscreen"
install -Dm0644 "$session/yuos-desktop-lock.pam" "$stage/etc/pam.d/yuos-desktop-lock"
install -Dm0644 "$session/yuos-desktop-lock-fingerprint.pam" "$stage/etc/pam.d/yuos-desktop-lock-fingerprint"
install -Dm0755 "$session/yuos-sign-in-profile" "$stage/usr/libexec/yuos-sign-in-profile"
for unit in yuos-sign-in-profile.service yuos-sign-in-profile.path; do
    install -Dm0644 "$session/$unit" "$stage/usr/lib/systemd/user/$unit"
done
install -Dm0755 "$session/yuos-switch-user" "$stage/usr/libexec/yuos-switch-user"
install -Dm0644 "$session/yuos-switch-user.conf" "$stage/usr/lib/tmpfiles.d/yuos-switch-user.conf"
for unit in yuos-switch-user@.service yuos-greetd@.service; do
    install -Dm0644 "$session/$unit" "$stage/usr/lib/systemd/system/$unit"
done
install -Dm0755 "$session/yuos-desktop-login" "$stage/usr/libexec/yuos-desktop-login"
for name in yuos-app-launch yuos-anr-dialog yuos-permission-dialog yuos-system-settings yuos-updates yuos-setup-update yuos-error-notify yuos-bug-report; do
    install -Dm0755 "$session/$name" "$stage/usr/libexec/$name"
done
install -Dm0644 "$session/org.yuos.desktop.settings.policy" \
    "$stage/usr/share/polkit-1/actions/org.yuos.desktop.settings.policy"
install -Dm0644 "$session/org.yuos.setup-update.policy" \
    "$stage/usr/share/polkit-1/actions/org.yuos.setup-update.policy"
install -Dm0644 "$session/20-yuos-switch-user.rules" \
    "$stage/usr/share/polkit-1/rules.d/20-yuos-switch-user.rules"
install -Dm0644 "$session/49-yuos-desktop.rules" \
    "$stage/usr/share/polkit-1/rules.d/49-yuos-desktop.rules"
install -Dm0644 "$session/org.yuos.desktop.locale.conf" \
    "$stage/usr/share/dbus-1/system.d/org.yuos.desktop.locale.conf"
install -Dm0644 "$session/yuos-setup-update.rules" \
    "$stage/usr/share/polkit-1/rules.d/yuos-setup-update.rules"
units="$stage/usr/lib/systemd/system"
for file in "$session"/yuos-update-*.service "$session"/yuos-update-*.timer; do
    install -Dm0644 "$file" "$units/${file##*/}"
done
install -d "$units/system-update.target.wants" "$units/timers.target.wants" "$units/multi-user.target.wants"
ln -s ../yuos-update-offline.service "$units/system-update.target.wants/"
ln -s ../yuos-update-automatic.timer "$units/timers.target.wants/"
ln -s ../yuos-driver-online.service "$units/multi-user.target.wants/"
ln -s ../bluetooth.service "$units/multi-user.target.wants/"
install -Dm0755 "$session/yuos-create-local-owner" "$stage/usr/libexec/yuos-create-local-owner"
install -Dm0755 "$session/yuos-desktop-locales" "$stage/usr/libexec/yuos-desktop-locales"
install -Dm0755 "$session/yuos-desktop-reviews" "$stage/usr/libexec/yuos-desktop-reviews"
install -Dm0644 "$session/greetd.toml" "$stage/etc/greetd/yuos-desktop.toml"
install -Dm0644 "$session/greetd.conf" "$stage/usr/lib/systemd/system/greetd.service.d/yuos-desktop.conf"
install -Dm0644 "$session/yuos-remote-desktop.service" "$stage/usr/lib/systemd/system/yuos-remote-desktop.service"
install -d "$stage/usr/lib/systemd/system/multi-user.target.wants"
ln -sf ../yuos-remote-desktop.service "$stage/usr/lib/systemd/system/multi-user.target.wants/"
install -Dm0644 "$session/72-yuos-remote-seat.rules" "$stage/usr/lib/udev/rules.d/72-yuos-remote-seat.rules"
install -Dm0644 "$session/yuos-remote-desktop-vkms.conf" "$stage/usr/lib/modprobe.d/yuos-remote-desktop-vkms.conf"
install -Dm0644 "$session/50-yuos-core-top-user-slice.conf" \
    "$units/user.slice.d/50-yuos-core-memory.conf"
install -Dm0644 "$session/50-yuos-core-user-slice.conf" \
    "$units/user-.slice.d/50-yuos-core-memory.conf"
install -Dm0644 "$session/50-yuos-core-user-service.conf" \
    "$units/user@.service.d/50-yuos-core-memory.conf"
install -Dm0644 "$session/50-yuos-sign-in-user-service.conf" \
    "$units/user@.service.d/50-yuos-sign-in.conf"
install -Dm0644 "$session/50-yuos-user-session-slice.conf" \
    "$stage/usr/lib/systemd/user/session.slice.d/50-yuos-core-memory.conf"
install -Dm0644 "$session/50-yuos-user-app-slice.conf" \
    "$stage/usr/lib/systemd/user/app.slice.d/50-yuos-app-limits.conf"
for svc in dconf.service xdg-desktop-portal-gtk.service ydotool.service; do
    install -Dm0644 "$session/50-yuos-session-slice-service.conf" \
        "$stage/usr/lib/systemd/user/${svc}.d/50-yuos-session-slice.conf"
done
install -Dm0644 "$session/yuos-memory-guard.service" \
    "$stage/usr/lib/systemd/user/yuos-memory-guard.service"
/usr/bin/cc -O2 -Wall -Wextra "$session/yuos-memory-guard.c" -o "$work/yuos-memory-guard"
strip "$work/yuos-memory-guard"
install -Dm0755 "$work/yuos-memory-guard" "$stage/usr/libexec/yuos-memory-guard"
install -Dm0644 "$project/rootfs/features/desktop/overlay/usr/lib/sysctl.d/60-yuos-desktop-responsiveness.conf" \
    "$stage/usr/lib/sysctl.d/60-yuos-desktop-responsiveness.conf"
install -Dm0644 "$session/yuos-desktop-accounts.conf" \
    "$units/yuosd.service.d/yuos-desktop-accounts.conf"
install -Dm0644 "$session/yuos-desktop-users.conf" "$stage/usr/lib/sysusers.d/yuos-desktop-users.conf"
install -Dm0644 "$session/hyprland-portals.conf" "$stage/usr/share/xdg-desktop-portal/hyprland-portals.conf"
install -Dm0644 "$session/yuos.portal" "$stage/usr/share/xdg-desktop-portal/portals/yuos.portal"
install -Dm0644 "$session/flathub.flatpakrepo" "$stage/usr/share/yuos/flatpak/flathub.flatpakrepo"
install -Dm0644 "$session/org.freedesktop.impl.portal.desktop.yuos.service" \
    "$stage/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.yuos.service"
install -Dm0755 "$session/yuos-file-portal" "$stage/usr/libexec/yuos-file-portal"
install -Dm0644 "$session/50-yuos-audio.conf" "$stage/usr/share/wireplumber/wireplumber.conf.d/50-yuos-audio.conf"
install -Dm0755 "$session/yuos-open-browser" "$stage/usr/local/bin/yuos-open-browser"
install -Dm0644 "$session/helium.desktop" "$stage/usr/local/share/applications/helium.desktop"
install -Dm0755 "$session/yuos-oobe" "$stage/usr/libexec/yuos-oobe"
for module in models regions updates; do
    install -Dm0644 "$session/yuos_oobe_${module}.py" "$stage/usr/libexec/yuos_oobe_${module}.py"
done
for file in "$session"/oobe/*; do
    install -Dm0644 "$file" "$stage/usr/share/yuos/oobe/${file##*/}"
done
for file in "$project"/assets/brand/avatars/*.png; do
    install -Dm0644 "$file" "$stage/usr/share/yuos/avatars/${file##*/}"
done
for file in "$project"/assets/brand/sounds/*.wav; do
    install -Dm0644 "$file" "$stage/usr/share/yuos/sounds/${file##*/}"
done
for wall in yuos-default.jpg yuos-daylight.jpg yuos-sage.jpg yuos-sand.jpg yuos-silk.jpg yuos-midnight.jpg; do
    install -Dm0644 "$project/assets/brand/wallpaper/$wall" "$stage/usr/share/backgrounds/yuos/$wall"
done
install -Dm0644 "$session/background-default" "$stage/usr/share/cosmic/com.yuos.Background/v1/all"
for file in "$session"/idle-defaults/*; do
    install -Dm0644 "$file" "$stage/usr/share/cosmic/com.yuos.Idle/v1/${file##*/}"
done
install -Dm0644 "$project/assets/brand/wallpaper/yuos-default-blurred.jpg" "$stage/usr/share/yuos/oobe/wallpaper-blurred.jpg"
install -Dm0644 "$project/assets/brand/wallpaper/NOTICE" "$license/wallpaper.NOTICE"
install -Dm0644 "$project/LICENSE" "$license/wallpaper.LICENSE"
install -Dm0644 "$session/yuos-driver-online.service" "$stage/usr/lib/systemd/system/yuos-driver-online.service"
install -Dm0755 "$session/70-yuos-driver-setup" "$stage/usr/lib/NetworkManager/dispatcher.d/70-yuos-driver-setup"

shell_build="$cache_root/system-desktop-build"
shell_install="$work/system-desktop-install"
shell_root="$stage/usr/lib/yuos/system-desktop"
if [[ -d "$cached_stage/usr/lib/yuos/system-desktop" \
    && -x "$cached_stage/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell" \
    && -f "$cached_shell_stamp" && "$(cat "$cached_shell_stamp")" == "$shell_bin_hash" ]]; then
    echo "  :: reusing cached yuos-desktop-shell binary and refreshing QML"
    install -d "$shell_root"
    cp -a "$cached_stage/usr/lib/yuos/system-desktop/." "$shell_root/"
    install -Dm0644 "$project/desktop/desktop-shell/apps/desktop-shell/app.json" "$shell_root/app.json"
    caelestia_src="$project/desktop/desktop-shell/native/caelestia"
    caelestia_dst="$shell_root/resources/usr/share/yuos-desktop-shell"
    for dir in assets components daemons modules services utils; do
        cp -a "$caelestia_src/$dir" "$caelestia_dst/"
    done
    cp -a "$caelestia_src/shell.qml" "$caelestia_dst/shell.qml"
else
(
    unset CMAKE_PREFIX_PATH PKG_CONFIG_PATH
    export CC=/usr/bin/cc CXX=/usr/bin/c++ INSTALL_DIR=/usr/share
    export PATH=/usr/bin:/bin:/usr/sbin:/sbin
    shell_fresh=()
    if [[ ! -f "$shell_build/CMakeCache.txt" ]]; then
        shell_fresh=(--fresh)
    fi
    cmake "${shell_fresh[@]}" -S "$project/desktop/desktop-shell/native" -B "$shell_build" -G Ninja \
        -DCMAKE_BUILD_TYPE=Release "-DGIT_REVISION=${YUOS_VERSION:?package version required}" \
        -DBUILD_TESTING=OFF "-DYUOS_QT_CACHE=$cache_root/system-desktop-qt" "-DYUOS_QT_JOBS=$jobs"
    cmake --build "$shell_build" --parallel "$jobs"
    rm -rf "$shell_install"
    install -d "$shell_install"
    DESTDIR="$shell_install" cmake --install "$shell_build" --prefix /usr
)
install -Dm0755 "$shell_install/usr/bin/yuos-desktop-shell" "$shell_root/bin/yuos-desktop-shell"
install -Dm0644 "$project/desktop/desktop-shell/apps/desktop-shell/app.json" "$shell_root/app.json"
install -d "$shell_root/resources/usr/share"
cp -a "$shell_install/usr/share/yuos-desktop-shell" "$shell_root/resources/usr/share/"
install -Dm0644 "$project/desktop/desktop-shell/native/LICENSE" \
    "$shell_root/resources/usr/share/yuos-desktop-shell/licenses/yuos-desktop-shell.LICENSE"
install -Dm0644 "$project/desktop/desktop-shell/PROVENANCE.md" \
    "$shell_root/resources/usr/share/yuos-desktop-shell/licenses/PROVENANCE.md"
install -Dm0644 "$project/desktop/desktop-shell/upstream.lock.json" \
    "$shell_root/resources/usr/share/yuos-desktop-shell/licenses/upstream.lock.json"
fi
qt_lib="$shell_root/resources/usr/share/yuos-desktop-shell/qt/lib"
for xkbname in libxkbcommon.so.0 libxkbcommon-x11.so.0; do
    if [ -e "/usr/lib/$pam_multiarch/$xkbname" ]; then
        install -m0644 "$(readlink -f "/usr/lib/$pam_multiarch/$xkbname")" "$qt_lib/$xkbname"
        patchelf --set-rpath '$ORIGIN' "$qt_lib/$xkbname"
    fi
done

fi

session="$project/desktop/hyprland-yuos/session"
install -Dm0644 "$session/yuos-location-agent.service" "$stage/usr/lib/systemd/user/yuos-location-agent.service"
install -Dm0755 "$session/yuos-automatic-timezone" "$stage/usr/libexec/yuos-automatic-timezone"
# NetworkManager runs scripts linked from no-wait.d at once, not after the others.
dispatcher="$stage/usr/lib/NetworkManager/dispatcher.d"
install -Dm0755 "$session/70-yuos-automatic-timezone" "$dispatcher/no-wait.d/70-yuos-automatic-timezone"
ln -sf no-wait.d/70-yuos-automatic-timezone "$dispatcher/70-yuos-automatic-timezone"
for unit in yuos-automatic-timezone.service yuos-automatic-timezone.path; do
    install -Dm0644 "$session/$unit" "$stage/usr/lib/systemd/system/$unit"
done
ln -sf ../yuos-automatic-timezone.path "$stage/usr/lib/systemd/system/multi-user.target.wants/"

# Query the target distro's shlibs database, not that of the image builder.
cd "$work"
mkdir -p debian
printf 'Source: yuos\n\nPackage: yuos-desktop\nArchitecture: any\nDescription: Yu OS Desktop\n' >debian/control
mapfile -d '' libraries < <(find "$native/lib" -type f -name '*.so.*' -print0)
mapfile -d '' shell_elfs < <(python3 - "$shell_root" <<'PY'
import os
from pathlib import Path
import sys

for path in sorted(Path(sys.argv[1]).rglob("*")):
    if path.is_file() and not path.is_symlink():
        with path.open("rb") as source:
            if source.read(4) == b"\x7fELF":
                sys.stdout.buffer.write(os.fsencode(path) + b"\0")
PY
)
shell_libargs=()
declare -A shell_libdirs=()
for file in "${shell_elfs[@]}"; do
    directory="${file%/*}"
    if [[ ! ${shell_libdirs[$directory]+present} ]]; then
        shell_libdirs["$directory"]=1
        shell_libargs+=("-l$directory")
    fi
done
for library in "${libraries[@]}" "${shell_elfs[@]}"; do
    objdump -p "$library" | sed -nE 's/^[[:space:]]+SONAME[[:space:]]+(.+)\.so\.(.+)$/\1 \2 yuos-desktop/p'
done | LC_ALL=C sort -u >debian/shlibs.local
mkdir "$stage/DEBIAN"
dpkg-shlibdeps -O -l"$native/lib" "${shell_libargs[@]}" -xyuos-desktop "$native/Hyprland" "$native/hyprctl" "${libraries[@]}" \
    "${shell_elfs[@]}" \
    "$stage/usr/lib/yuos/bin/yuos-display-host" "$stage/usr/local/bin/yuos-display-session" \
    "$stage/usr/lib/yuos/bin/yuos-file-manager" \
    "$stage/usr/lib/yuos/bin/yuos-remote-desktop" \
    "$stage/usr/libexec/yuos-memory-guard" \
    "$stage/usr/lib/$pam_multiarch/security/pam_yuos_display.so" \
    | sed -n 's/^shlibs:Depends=//p' \
    | sed -E 's/libxkbcommon-x11-0 \([^)]*\)/libxkbcommon-x11-0/g; s/libxkbcommon0 \([^)]*\)/libxkbcommon0/g' \
    >"$work/runtime-depends"
rmdir "$stage/DEBIAN"
test -s "$work/runtime-depends"
rm -rf "$cached_stage.tmp" "$cached_stage"
mkdir -p "$cached_stage.tmp"
cp -a "$stage/." "$cached_stage.tmp/"
mv "$cached_stage.tmp" "$cached_stage"
cp -a "$work/runtime-depends" "$cached_deps"
printf '%s\n' "$desktop_input_hash" >"$cached_stamp"
printf '%s\n' "$compositor_hash" >"$cached_compositor_stamp"
printf '%s\n' "$shell_bin_hash" >"$cached_shell_stamp"
