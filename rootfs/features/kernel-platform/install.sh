#!/usr/bin/env bash
set -euo pipefail

source "$PROJECT_DIR/scripts/lib/chroot-apt.sh"

platform="${YUOS_PLATFORM:?kernel-platform requires YUOS_PLATFORM}"
builder="$PROJECT_DIR/scripts/platform_kernels.py"
mode=()
if [[ $platform == aarch64-qualcomm && ,${FEATURES:-}, == *,installer,* ]]; then
    mode=(--board-tools)
elif [[ $platform == aarch64-apple ]]; then
    mode=(--apple-tools)
fi
identity=$(python3 "$builder" "$platform" "${mode[@]}" --describe)
read -r architecture release boot_args <<<"$identity"
if [[ $architecture != "$DEB_ARCH" ]]; then
    echo "error: $platform requires $architecture target packages, not $DEB_ARCH" >&2
    exit 1
fi
if [[ ! -x "$ROOTFS/usr/sbin/update-initramfs" ]]; then
    echo "error: kernel-platform requires the kernel feature first" >&2
    exit 1
fi

stage=$(mktemp -d "$ROOTFS/tmp/yuos-platform.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
if compgen -G "$PROJECT_DIR/build/drivers/linux-image-${release}_*.deb" >/dev/null; then
    echo "  :: using the published drivers in build/drivers"
    artifacts="$stage/packages"
    install -Dm0644 -t "$artifacts" "$PROJECT_DIR"/build/drivers/*.deb
elif [[ $platform == aarch64-qualcomm || $platform == aarch64-n1x || $platform == aarch64-gb10 ]]; then
    install -d "$stage"/{scripts,packaging/nvidia}
    install -m0644 "$PROJECT_DIR"/scripts/{platform_kernels,surface_laptop7,nvidia_platform}.py "$stage/scripts/"
    install -m0644 "$PROJECT_DIR"/packaging/platform-kernels.json \
        "$PROJECT_DIR"/packaging/surface-romulus*.dtso \
        "$PROJECT_DIR"/packaging/{surface-romulus-camss.patch,thinkpad-t14s-camera.dtso} \
        "$PROJECT_DIR"/packaging/n1x-surface-laptop-ultra-*.patch \
        "$stage/packaging/"
    install -m0644 "$PROJECT_DIR"/packaging/nvidia/* "$stage/packaging/nvidia/"
    build_packages=(build-essential pkg-config zstd device-tree-compiler patch bc bison flex cpio gawk
        pahole libdw-dev libelf-dev libssl-dev zlib1g-dev libzstd-dev openssl kmod)
    if [[ ${mode[0]:-} == --board-tools ]]; then
        install -m0644 "$PROJECT_DIR"/scripts/{surface_pro11,qualcomm_audio,qualcomm_firmware}.py "$stage/scripts/"
        build_packages+=(systemd-dev libudev-dev meson ninja-build cmake ca-certificates alsa-utils m4
            autoconf automake libtool libyaml-dev libbsd-dev python3-yaml python3-dev
            libglib2.0-dev libqmi-glib-dev libqrtr-glib-dev libprotobuf-c-dev protobuf-c-compiler protobuf-compiler
            libgudev-1.0-dev libpolkit-gobject-1-dev cryptsetup-initramfs)
    elif [[ $platform == aarch64-n1x ]]; then
        build_packages+=(7zip)
    fi
    ensure_rootfs_apt_lists "$ROOTFS" -qq
    chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
        install -y --no-install-recommends "${build_packages[@]}" </dev/null
    chroot "$ROOTFS" env PYTHONDONTWRITEBYTECODE=1 python3 "${stage#"$ROOTFS"}/scripts/platform_kernels.py" \
        "$platform" "${mode[@]}" --output "${stage#"$ROOTFS"}/packages"
    artifacts="$stage/packages"
elif [[ ${mode[0]:-} == --apple-tools ]]; then
    apple="$PROJECT_DIR/rootfs/features/kernel-platform/apple"
    assets="$stage/rootfs/features/kernel-platform/apple"
    install -d "$stage"/{scripts,packaging} "$assets"
    install -m0644 "$PROJECT_DIR"/scripts/{platform_kernels,surface_laptop7,asahi_boot,asahi_kernel,asahi_audio,asahi_touch_id,asahi_mesa}.py \
        "$stage/scripts/"
    install -m0644 "$PROJECT_DIR/packaging/platform-kernels.json" "$stage/packaging/"
    install -m0644 "$apple"/{yuos-asahi-audio,yuos-asahi-fprintd,yuos-asahi-touch-id,yuos-asahi-touch-id.service} "$assets/"
    install -m0644 "$apple"/{70-yuos-asahi-fprintd.conf,80-yuos-asahi-touch-id.conf,70-yuos-asahi-touch-id.rules,99-yuos-asahi-neo.conf} "$assets/"
    ensure_rootfs_apt_lists "$ROOTFS" -qq
    chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
        install -y --no-install-recommends build-essential pkg-config zstd patch meson ninja-build \
        bc bison flex swig python3-pyelftools device-tree-compiler libgnutls28-dev \
        clang-22 llvm-22 lld-22 clang-18 llvm-18 lld-18 libclang-18-dev \
        cpio pahole libdw-dev openssl kmod \
        "cargo/$SUITE-backports" "rustc/$SUITE-backports" libasound2-dev \
        libglib2.0-dev libgusb-dev libpixman-1-dev libssl-dev libudev-dev libgudev-1.0-dev systemd-dev \
        cmake python3-mako python3-yaml python3-packaging \
        llvm-19-dev clang-19 libclang-19-dev libclang-cpp19-dev libllvmspirvlib-19-dev spirv-tools glslang-tools \
        libdrm-dev libexpat1-dev libvulkan-dev libdisplay-info-dev zlib1g-dev libzstd-dev libelf-dev \
        libwayland-dev libwayland-egl-backend-dev wayland-protocols \
        libx11-xcb-dev libxcb-dri3-dev libxcb-present-dev libxcb-xfixes0-dev libxcb-randr0-dev libxcb-sync-dev \
        libxcb-keysyms1-dev libxcb-shm0-dev libxrandr-dev libxshmfence-dev \
        libglvnd-dev libxcb-glx0-dev libxext-dev libxfixes-dev libxxf86vm-dev libsensors-dev </dev/null
    chroot "$ROOTFS" env PYTHONDONTWRITEBYTECODE=1 python3 "${stage#"$ROOTFS"}/scripts/platform_kernels.py" \
        "$platform" "${mode[@]}" --output "${stage#"$ROOTFS"}/packages"
    artifacts="$stage/packages"
elif [[ $platform == x86-surface-laptop-7-intel ]]; then
    install -d "$stage"/{scripts,packaging,cache,packages} \
        "$PROJECT_DIR/build/platform-kernels/cache" \
        "$PROJECT_DIR/build/platform-kernels/$platform"
    if compgen -G "$PROJECT_DIR/build/platform-kernels/$platform/yuos-surface-laptop-7_*.deb" >/dev/null \
        && compgen -G "$PROJECT_DIR/build/platform-kernels/$platform/linux-image-*.deb" >/dev/null \
        && compgen -G "$PROJECT_DIR/build/platform-kernels/$platform/gstreamer1.0-libcamera_*.deb" >/dev/null; then
        echo "  :: reusing cached platform packages for $platform"
        cp -a "$PROJECT_DIR/build/platform-kernels/$platform/." "$stage/packages/"
    else
        cp -a "$PROJECT_DIR/build/platform-kernels/cache/." "$stage/cache/" 2>/dev/null || true
        install -m0644 "$PROJECT_DIR"/scripts/{platform_kernels,surface_laptop7}.py "$stage/scripts/"
        install -m0644 "$PROJECT_DIR/packaging/platform-kernels.json" "$stage/packaging/"
        ensure_rootfs_apt_lists "$ROOTFS" -qq
        chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
            install -y --no-install-recommends \
            build-essential pkg-config meson ninja-build cmake bc flex bison pahole kmod \
            libelf-dev libssl-dev systemd-dev libudev-dev patch ca-certificates \
            debhelper dh-sequence-python3 libdrm-dev libdw-dev libevent-dev libgnutls28-dev \
            libgstreamer-plugins-base1.0-dev libgstreamer1.0-dev libjpeg-dev liblttng-ust-dev \
            libpython3-dev libsdl2-dev libtiff-dev libyaml-dev libyuv-dev openssl \
            python3-jinja2 python3-ply python3-pybind11 python3-yaml qt6-base-dev </dev/null
        chroot "$ROOTFS" env -u ARCH PYTHONDONTWRITEBYTECODE=1 python3 "${stage#"$ROOTFS"}/scripts/platform_kernels.py" \
            "$platform" --cache "${stage#"$ROOTFS"}/cache" --output "${stage#"$ROOTFS"}/packages"
        cp -a "$stage/cache/." "$PROJECT_DIR/build/platform-kernels/cache/" 2>/dev/null || true
        cp -a "$stage/packages/." "$PROJECT_DIR/build/platform-kernels/$platform/"
    fi
    artifacts="$stage/packages"
else
    python3 "$builder" "$platform" --output "$stage"
    artifacts=$stage
fi
chmod 0755 "$stage"
inside="${artifacts#"$ROOTFS"}"
packages=()
for file in "$artifacts"/linux-image-*.deb "$artifacts"/yuos-nvidia-platform_*.deb; do
    [[ -f $file ]] && packages+=("$inside/${file##*/}")
done
if [[ $platform == x86-t2 ]]; then
    t2=("$artifacts"/yuos-t2-support_*.deb)
    test -f "${t2[0]}"
    packages+=("$inside/${t2[0]##*/}")
fi
if [[ $platform == x86-surface-laptop-7-intel ]]; then
    for file in "$artifacts"/{yuos-surface-laptop-7,libcamera*,gstreamer1.0-libcamera}_*.deb; do
        test -f "$file"
        packages+=("$inside/${file##*/}")
    done
    packages+=(alsa-ucm-conf libspa-0.2-libcamera firmware-iwlwifi firmware-intel-graphics firmware-intel-misc firmware-sof-signed wireless-regdb)
fi
if [[ $platform == aarch64-qualcomm ]]; then
    radio=("$artifacts"/yuos-surface-snapdragon-radio_*.deb)
    test -f "${radio[0]}"
    packages+=("$inside/${radio[0]##*/}")
    if (( ${#mode[@]} )); then
        index=("$artifacts"/yuos-qualcomm-firmware-index_*.deb)
        test -f "${index[0]}"
        packages+=("$inside/${index[0]##*/}")
        cache="$ROOTFS/usr/share/yuos/driver-cache/surface-laptop-7-snapdragon"
        install -d "$cache"
        install -m0644 "$artifacts"/{yuos-surface-snapdragon-iptsd,yuos-surface-snapdragon-touchpad,alsa-ucm-conf}_*.deb "$cache/"
        cache="$ROOTFS/usr/share/yuos/driver-cache/surface-laptop-8-snapdragon"
        install -d "$cache"
        install -m0644 "$artifacts"/{yuos-surface-laptop-8-snapdragon,alsa-ucm-conf}_*.deb "$cache/"
        cache="$ROOTFS/usr/share/yuos/driver-cache/surface-pro-11-snapdragon"
        install -d "$cache"
        install -m0644 "$artifacts"/{yuos-surface-snapdragon-iptsd,yuos-surface-pro-11-snapdragon,yuos-surface-pro-11-sensors,alsa-ucm-conf}_*.deb "$cache/"
        cache="$ROOTFS/usr/share/yuos/driver-cache/qualcomm-model-audio"
        install -d "$cache"
        install -m0644 "$artifacts"/{yuos-qualcomm-model-audio,alsa-ucm-conf}_*.deb "$cache/"
    fi
fi
if [[ $platform == aarch64-apple ]]; then
    for file in "$artifacts"/{yuos-asahi-audio,yuos-asahi-touch-id,yuos-asahi-vulkan,yuos-asahi-opengl}_*.deb; do
        test -f "$file"
        packages+=("$inside/${file##*/}")
    done
    packages+=("triforce-lv2/$SUITE-backports" wireplumber
        mesa-vulkan-drivers libwayland-client0
        libegl-mesa0 libglx-mesa0 libgbm1)
fi
if [[ $platform == aarch64-n1x ]]; then
    audio=("$artifacts"/yuos-proart-p14-audio_*.deb)
    test -f "${audio[0]}"
    # The installer adds it only on a ProArt P14.
    install -Dm0644 -t "$ROOTFS/usr/share/yuos/driver-cache/asus-proart-p14" "${audio[0]}"
    # systemd-boot alone brings its signed EFI binary, under another name.
    packages+=(systemd-boot systemd-boot-efi)
fi
ensure_rootfs_apt_lists "$ROOTFS" -qq
chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
    install -y --no-install-recommends "${packages[@]}" </dev/null

if [[ $platform == x86-t2 ]]; then
    chroot "$ROOTFS" /usr/bin/systemctl enable yuos-t2-fan.service
fi

if [[ $platform == aarch64-apple ]]; then
    apple="$PROJECT_DIR/rootfs/features/kernel-platform/apple"
    install -d "$ROOTFS/usr/lib/yuos/asahi"
    install -m0644 "$artifacts"/boot{,-j700}.bin "$artifacts/platform-sources.json" "$ROOTFS/usr/lib/yuos/asahi/"
    cp -a "$artifacts/boot-licenses" "$ROOTFS/usr/lib/yuos/asahi/"
    install -Dm0755 "$apple/yuos-asahi-import-firmware" "$ROOTFS/usr/sbin/yuos-asahi-import-firmware"
    install -Dm0755 "$apple/yuos-asahi-vendor-initramfs" "$ROOTFS/usr/share/initramfs-tools/hooks/yuos-asahi-vendor"
    chroot "$ROOTFS" /usr/bin/systemctl enable yuos-asahi-audio.service
    if [[ ,${FEATURES:-}, == *,local-user,* ]]; then
        install -m0644 "$artifacts/stage1-j700.bin" "$ROOTFS/usr/lib/yuos/asahi/"
        service=yuos-asahi-vendor-firmware.service
        install -Dm0644 "$apple/$service" "$ROOTFS/usr/lib/systemd/system/$service"
        chroot "$ROOTFS" /usr/bin/systemctl enable "$service"
    fi
fi

if [[ $platform == aarch64-n1x ]]; then
    n1x="$PROJECT_DIR/rootfs/features/kernel-platform/n1x"
    install -Dm0644 "$n1x/n1x-boot.sh" "$ROOTFS/usr/lib/yuos/hw/n1x-boot.sh"
    install -Dm0755 "$n1x/yuos-n1x-setup" "$ROOTFS/usr/lib/yuos/hw/yuos-n1x-setup"
    install -Dm0755 "$n1x/yuos-n1x-gpu-memory" "$ROOTFS/usr/lib/yuos/hw/yuos-n1x-gpu-memory"
    install -Dm0755 "$n1x/yuos-n1x-backlight" "$ROOTFS/usr/share/initramfs-tools/scripts/init-premount/yuos-n1x-backlight"
    install -Dm0644 "$n1x/70-yuos-n1x-cppc.rules" "$ROOTFS/usr/lib/udev/rules.d/70-yuos-n1x-cppc.rules"
    install -Dm0644 "$n1x/71-yuos-n1x-ssd.rules" "$ROOTFS/usr/lib/udev/rules.d/71-yuos-n1x-ssd.rules"
    install -Dm0644 "$n1x/yuos-n1x-cppc.service" "$ROOTFS/usr/lib/systemd/system/yuos-n1x-cppc.service"
    install -Dm0755 "$n1x/yuos-n1x-sleep" "$ROOTFS/usr/lib/systemd/system-sleep/yuos-n1x-sleep"
    install -Dm0644 "$n1x/99-yuos-n1x.quirks" "$ROOTFS/usr/share/libinput/99-yuos-n1x.quirks"
    ucm="$ROOTFS/usr/share/alsa/ucm2"
    install -Dm0644 -t "$ucm/MediaTek/mt8901-soundwir" "$n1x"/ucm/*.conf
    install -d "$ucm/conf.d/mt8901-soundwir"
    ln -sfn ../../MediaTek/mt8901-soundwir/mt8901-soundwir.conf "$ucm/conf.d/mt8901-soundwir/mt8901-soundwir.conf"
    chroot "$ROOTFS" /usr/bin/systemctl enable yuos-n1x-cppc.service
    chroot "$ROOTFS" /usr/sbin/update-initramfs -u -k "$release"
fi

if [[ $platform == aarch64-gb10 ]]; then
    gb10="$PROJECT_DIR/rootfs/features/kernel-platform/gb10"
    install -Dm0755 "$gb10/yuos-gb10-cpuidle" "$ROOTFS/usr/lib/yuos/hw/yuos-gb10-cpuidle"
    install -Dm0644 "$gb10/70-yuos-gb10-cpuidle.rules" "$ROOTFS/usr/lib/udev/rules.d/70-yuos-gb10-cpuidle.rules"
    install -Dm0644 "$gb10/yuos-gb10-cpuidle.service" "$ROOTFS/usr/lib/systemd/system/yuos-gb10-cpuidle.service"
    chroot "$ROOTFS" /usr/bin/systemctl enable yuos-gb10-cpuidle.service
    install -d "$ROOTFS/etc/systemd/sleep.conf.d"
    cat > "$ROOTFS/etc/systemd/sleep.conf.d/60-yuos-gb10.conf" <<'EOF'
[Sleep]
AllowSuspend=no
AllowHibernation=no
AllowSuspendThenHibernate=no
AllowHybridSleep=no
EOF
fi

install -d "$ROOTFS/etc/default/grub.d"
printf 'GRUB_TOP_LEVEL="/boot/vmlinuz-%s"\n' "$release" >"$ROOTFS/etc/default/grub.d/60-yuos-platform.cfg"
if [[ ${mode[0]:-} == --board-tools ]]; then
    # Only the matching Surface entries can write or restore a hibernation image.
    printf '%s\n' 'export YUOS_QCOM_LINUX="${GRUB_CMDLINE_LINUX:-}"' \
        'GRUB_CMDLINE_LINUX="$YUOS_QCOM_LINUX noresume nohibernate"' \
        >>"$ROOTFS/etc/default/grub.d/60-yuos-platform.cfg"
fi
if [[ -n $boot_args ]]; then
    printf 'GRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX %s"\n' "$boot_args" >>"$ROOTFS/etc/default/grub.d/60-yuos-platform.cfg"
fi
test -s "$ROOTFS/boot/vmlinuz-$release"
test -s "$ROOTFS/boot/initrd.img-$release"
if [[ $platform == x86-surface-laptop-7-intel ]]; then
    chroot "$ROOTFS" lsinitramfs "/boot/initrd.img-$release" |
        grep -E '/updates/yuos-surface/surface_aggregator_registry\.ko$' >/dev/null
fi
