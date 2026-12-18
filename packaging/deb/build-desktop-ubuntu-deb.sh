#!/usr/bin/env bash
# packaging/deb/build-desktop-ubuntu-deb.sh — derive
# yuos-desktop-ubuntu_<version>_<arch>.deb from the Debian desktop stage.
#
# The Ubuntu package carries the same desktop payload but leaves the host
# alone: it drops Yu-distro-wide boot, update and policy files, bundles the
# few shared libraries Ubuntu ships under different sonames, and runs the
# greeter on the bundled Quickshell instead of Debian's.

set -euo pipefail

if [ $# -ne 2 ]; then
    echo "usage: $0 <debian-desktop-stage> <rootfs>" >&2
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"
source "$PROJECT_DIR/scripts/lib/arch.sh"
source "$PROJECT_DIR/scripts/lib/package-version.sh"

DEBIAN_STAGE="$1"
ROOTFS="$2"
VERSION="$(package_version "$PROJECT_DIR")"
OUT_DIR="$PROJECT_DIR/build/debs"
META="$SCRIPT_DIR/yuos-desktop-ubuntu"
MULTIARCH="$(dpkg-architecture -a"$DEB_ARCH" -qDEB_HOST_MULTIARCH)"
NATIVE_DEPS="${YUOS_DESKTOP_RUNTIME_DEPS:?native dependency scan is required}"

stage="$(dirname "$DEBIAN_STAGE")/ubuntu"
case "$stage" in
    "$ROOTFS"/*) ;;
    *) echo "error: Debian desktop stage must live inside $ROOTFS" >&2; exit 1 ;;
esac
inside="${stage#"$ROOTFS"}"
rm -rf -- "$stage"
cp -a -- "$DEBIAN_STAGE" "$stage"
trap 'rm -rf -- "$stage"' EXIT
rm -rf -- "$stage/DEBIAN"

# Ubuntu owns boot, updates, power-off, fonts, MIME defaults and global policy.
# The Yu OS session needs the Yu OS login's display host, so other display
# managers must not list it.
rm -rf -- \
    "$stage/etc/default/grub.d/60-yuos-desktop-recovery.cfg" \
    "$stage/etc/systemd/zram-generator.conf" \
    "$stage/etc/apt/apt.conf.d/20auto-upgrades" \
    "$stage/etc/apt/apt.conf.d/60yuos-appstream-icons" \
    "$stage/etc/xdg/mimeapps.list" \
    "$stage/etc/profile.d/yuos-cursor.sh" \
    "$stage/etc/fonts/conf.d/60-yuos-defaults.conf" \
    "$stage/etc/polkit-1/rules.d/40-yuos.rules" \
    "$stage/usr/share/plymouth/themes/yuos" \
    "$stage/usr/lib/systemd/system.conf.d/10-yuos-shutdown.conf" \
    "$stage/usr/lib/systemd/user.conf.d/10-yuos-shutdown.conf" \
    "$stage/usr/lib/systemd/user/mpris-proxy.service.d/10-yuos-shutdown.conf" \
    "$stage/usr/lib/systemd/system/multi-user.target.wants/bluetooth.service" \
    "$stage/usr/lib/systemd/system/multi-user.target.wants/yuos-driver-online.service" \
    "$stage/usr/lib/systemd/system/yuos-driver-online.service" \
    "$stage/usr/lib/systemd/system/multi-user.target.wants/yuos-flatpak-defaults.service" \
    "$stage/usr/lib/systemd/system/yuos-flatpak-defaults.service" \
    "$stage/usr/share/wayland-sessions/yuos.desktop"
for unit in halt kexec poweroff reboot; do
    rm -f -- "$stage/usr/lib/systemd/system/plymouth-$unit.service.d/yuos-desktop.conf"
done

cp -a -- "$META/files/." "$stage/"
sed -i 's/^OnlyShowIn=.*/OnlyShowIn=Hyprland;/' "$stage/etc/xdg/autostart/copyq.desktop"

# Session-scoped through pam_env instead of the host-wide /etc/environment.
cat >> "$stage/usr/share/yuos/desktop-session.env" <<'EOF'
XCURSOR_THEME=Bibata-Modern-Classic
XCURSOR_SIZE=24
GTK_IM_MODULE=fcitx
QT_IM_MODULE=fcitx
XMODIFIERS=@im=fcitx
SDL_IM_MODULE=fcitx
GLFW_IM_MODULE=ibus
EOF

shell_bin=/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell
if grep -rlE '/usr/bin/quickshell|\bqs ipc\b' "$stage/usr/libexec" "$stage/usr/local/bin" "$stage/usr/lib/yuos/bin" "$stage/etc/xdg/hypr"; then
    echo "error: Ubuntu desktop still references Debian quickshell" >&2
    exit 1
fi
for launcher in yuos-greeter yuos-oobe; do
    if ! grep -qF "$shell_bin" "$stage/usr/libexec/$launcher"; then
        echo "error: Ubuntu desktop launcher does not use bundled Quickshell: $launcher" >&2
        exit 1
    fi
done

# Debian sonames that Ubuntu 26.04 does not ship.
hypr_lib="usr/libexec/yuos-hyprland/lib"
qt_lib="usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/qt/lib"
bundle() {
    local dest="$1"; shift
    local name
    for name in "$@"; do
        cp -L -- "$ROOTFS/usr/lib/$MULTIARCH/$name" "$stage/$dest/$name"
        chroot "$ROOTFS" patchelf --set-rpath '$ORIGIN' "$inside/$dest/$name"
    done
}
mapfile -t absl < <(find "$ROOTFS/usr/lib/$MULTIARCH" -maxdepth 1 -name 'libabsl_*.so.*' \
    -regex '.*\.so\.[0-9]+$' -printf '%f\n')
bundle "$hypr_lib" libre2.so.11 libdisplay-info.so.2 libjpeg.so.62 libxml2.so.2 "${absl[@]}"
bundle "$qt_lib" libicuuc.so.76 libicui18n.so.76 libicudata.so.76 libjpeg.so.62

NATIVE_DEPS="$(tr ',' '\n' <<<"$NATIVE_DEPS" | sed 's/^ *//' \
    | grep -Ev '^(libabsl[0-9]+|libre2-[0-9]+[a-z0-9-]*|libdisplay-info2|libicu76|libjpeg62-turbo|libxml2)( |$)' \
    | paste -sd, | sed 's/,/, /g')"
APP_DEPS="$(python3 "$PROJECT_DIR/scripts/app_packages.py" check \
    --variant desktop --architecture "$DEB_ARCH" --stage "$stage" \
    --preinstall-policy verify --print-depends)"
APP_RECOMMENDS="$(python3 "$PROJECT_DIR/scripts/app_packages.py" check \
    --variant desktop --architecture "$DEB_ARCH" --stage "$stage" \
    --preinstall-policy verify --print-recommends)"

DPKG_DEB_THREADS=()
if dpkg-deb --help 2>/dev/null | grep -q -- '--threads-max'; then
    DPKG_DEB_THREADS=(--threads-max=0)
fi
FAKEROOT=""
if [ "$(id -u)" -ne 0 ] && command -v fakeroot >/dev/null 2>&1; then
    FAKEROOT="fakeroot --"
fi

THERMALD_DEP="${THERMALD_PKG:+$THERMALD_PKG, }"
VAAPI_INTEL_NONFREE_DEP="${VAAPI_INTEL_NONFREE_PKG:+$VAAPI_INTEL_NONFREE_PKG, }"

install -d -m 0755 "$stage/DEBIAN" "$OUT_DIR"
sed -e "s/__VERSION__/$VERSION/g" -e "s/__ARCH__/$DEB_ARCH/g" \
    -e "s/__ABI__/1/g" \
    -e "s/__APP_DEPS__/$APP_DEPS/g" \
    -e "s/__APP_RECOMMENDS__/$APP_RECOMMENDS/g" \
    -e "s/__NATIVE_DEPS__/$NATIVE_DEPS/g" \
    -e "s/__MIN_CORE__/1:0.1.0/g" \
    -e "s/__THERMALD_DEP__/$THERMALD_DEP/g" \
    -e "s/__VAAPI_INTEL_NONFREE_DEP__/$VAAPI_INTEL_NONFREE_DEP/g" \
    "$META/control" > "$stage/DEBIAN/control"
install -m 644 "$META/conffiles" "$META/templates" "$stage/DEBIAN/"
install -m 755 "$META/config" "$META/postinst" "$META/prerm" "$META/postrm" "$stage/DEBIAN/"

FILE_VERSION="${VERSION//:/%3a}"
OUT="$OUT_DIR/yuos-desktop-ubuntu_${FILE_VERSION}_${DEB_ARCH}.deb"
echo ":: dpkg-deb --build yuos-desktop-ubuntu -> $OUT"
$FAKEROOT dpkg-deb --root-owner-group "${DPKG_DEB_THREADS[@]}" --build "$stage" "$OUT" >/dev/null
