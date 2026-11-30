#!/usr/bin/env bash
# rootfs/features/installer/install.sh — wire Calamares onto a Live ISO.
#
# What this script does:
#  - Copies the installer overlay and branding assets
#    into the rootfs at /etc/calamares/.
#  - Marks /etc/yuos/installer-xstartup and /etc/profile.d/yuos-installer.sh
#    executable; the profile.d hook is what auto-starts X on tty1 login.
#  - Gives the live "user" account passwordless sudo for the duration of
#    the install (live-config also does this, but we make it explicit so
#    Calamares can call privileged helpers via pkexec/sudo).
#
# Inherited from environment: ROOTFS, SCRIPT_DIR.

set -euo pipefail
umask 022

source "$PROJECT_DIR/scripts/lib/chroot-apt.sh"

FEATURE_DIR="$SCRIPT_DIR/features/installer"

# 1. Apply overlay.
if [ -d "$FEATURE_DIR/overlay" ]; then
    echo "  :: applying installer overlay"
    (umask 022; cp -a --no-preserve=mode,ownership "$FEATURE_DIR/overlay/." "$ROOTFS/")
fi
branding="$ROOTFS/etc/calamares/branding/yuos"
install -m0644 "$PROJECT_DIR/assets/brand/yuos-icon-192.png" "$branding/logo.png"
install -m0644 "$PROJECT_DIR/assets/brand/yuos-wordmark.svg" "$branding/welcome.svg"

# 2. Mark the autostart hook + Xstartup script executable.
chmod 755 "$ROOTFS/etc/profile.d/yuos-installer.sh"
chmod 755 "$ROOTFS/etc/yuos/installer-xstartup"
chmod 755 "$ROOTFS/usr/lib/yuos/init/cleanup-installer-target.sh"

# 3. Passwordless sudo for the live user (live-config creates "user" at
#    boot, member of the sudo group). live-config also sets sudoers,
#    but installing our own override makes the dependency explicit and
#    survives live-config behavior changes.
mkdir -p "$ROOTFS/etc/sudoers.d"
cat > "$ROOTFS/etc/sudoers.d/yuos-installer" <<'EOF'
# Allow the live user to run Calamares (which calls partitioning + grub
# helpers) without typing a password. Burned into the live image only;
# the target system Calamares creates has its own users + sudoers config.
user ALL=(ALL) NOPASSWD:ALL
EOF
chmod 0440 "$ROOTFS/etc/sudoers.d/yuos-installer"

if [ -x "$ROOTFS/usr/libexec/yuos-oobe" ]; then
    if [ "$DEB_ARCH" = amd64 ]; then
        driver_cache="$PROJECT_DIR/build/platform-kernels/amd64-driver-cache"
        driver_stamp="$driver_cache/.stamp"
        driver_hash="$(sha256sum \
            "$PROJECT_DIR"/scripts/{amd64_hardware,platform_kernels,surface_laptop7}.py \
            "$PROJECT_DIR/packaging/platform-kernels.json" \
            "$PROJECT_DIR"/packaging/camlink/* \
            "$PROJECT_DIR"/packaging/ipu7/* \
            | sha256sum | awk '{print $1}')"
        if [ -f "$driver_stamp" ] && [ "$(cat "$driver_stamp")" = "$driver_hash" ] \
            && compgen -G "$driver_cache/*/*.deb" >/dev/null; then
            echo "  :: reusing cached AMD64 hardware driver packs ($driver_hash)"
            install -d "$ROOTFS/usr/share/yuos/driver-cache"
            cp -a "$driver_cache/." "$ROOTFS/usr/share/yuos/driver-cache/"
            rm -f "$ROOTFS/usr/share/yuos/driver-cache/.stamp"
        else
            hardware=$(mktemp -d "$ROOTFS/tmp/yuos-amd64-hardware.XXXXXX")
            trap 'rm -rf -- "$hardware"' EXIT
            install -d "$hardware"/{scripts,packaging,cache,output} "$PROJECT_DIR/build/platform-kernels/cache"
            cp -a "$PROJECT_DIR/build/platform-kernels/cache/." "$hardware/cache/" 2>/dev/null || true
            install -m0644 "$PROJECT_DIR"/scripts/{amd64_hardware,platform_kernels,surface_laptop7}.py "$hardware/scripts/"
            install -m0644 "$PROJECT_DIR/packaging/platform-kernels.json" "$hardware/packaging/"
            install -d "$hardware/packaging/"{camlink,ipu7}
            install -m0644 "$PROJECT_DIR"/packaging/camlink/* "$hardware/packaging/camlink/"
            install -m0644 "$PROJECT_DIR"/packaging/ipu7/* "$hardware/packaging/ipu7/"
            ensure_rootfs_apt_lists "$ROOTFS" -qq
            chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
                install -y --no-install-recommends build-essential pkg-config autoconf automake libtool patch \
                libglib2.0-dev libxml2-dev libsystemd-dev libnl-3-dev libnl-genl-3-dev libupower-glib-dev \
                cmake ninja-build "libdw-dev/$SUITE-backports" "libelf-dev/$SUITE-backports" \
                libjsoncpp-dev libdrm-dev libexpat1-dev libjpeg62-turbo-dev libyuv-dev \
                libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
                "cargo/$SUITE-backports" "rustc/$SUITE-backports" libudev-dev libusb-1.0-0-dev </dev/null
            inside=${hardware#"$ROOTFS"}
            chroot "$ROOTFS" env -u ARCH python3 -B "$inside/scripts/amd64_hardware.py" \
                --cache "$inside/cache" --output "$inside/output"
            cp -a "$hardware/cache/." "$PROJECT_DIR/build/platform-kernels/cache/" 2>/dev/null || true
            rm -rf "$driver_cache.tmp" "$driver_cache"
            mkdir -p "$driver_cache.tmp"
            cp -a "$hardware/output/." "$driver_cache.tmp/"
            printf '%s\n' "$driver_hash" >"$driver_cache.tmp/.stamp"
            mv "$driver_cache.tmp" "$driver_cache"
            install -d "$ROOTFS/usr/share/yuos/driver-cache"
            cp -a "$hardware/output/." "$ROOTFS/usr/share/yuos/driver-cache/"
        fi
    fi
    chroot "$ROOTFS" /usr/lib/yuos/hw/yuos-driver-setup --stage-offline
fi

echo "  :: Calamares configured; X autostarts on tty1 login"
