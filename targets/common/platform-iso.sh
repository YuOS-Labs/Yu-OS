# Shared by the live and installer ISO targets.

select_iso_platform() {
    local role=$1 identity architecture
    local -a mode=()
    ISO_FEATURES=$2
    PLATFORM_RELEASE=
    PLATFORM_SUFFIX=
    PLATFORM_BOOT_ARGS=
    if [[ ,$ISO_FEATURES, != *,desktop,* ]]; then
        if [[ ,$ISO_FEATURES, == *,live,* ]]; then
            ISO_FEATURES=${ISO_FEATURES/,live,/,desktop,live,}
        else
            ISO_FEATURES="$ISO_FEATURES,desktop"
        fi
    fi
    if [[ -z ${YUOS_PLATFORM:-} ]]; then
        if [[ $role == installer && $DEB_ARCH == amd64 && ,$ISO_FEATURES, == *,desktop,* ]]; then
            ISO_FEATURES=${ISO_FEATURES/,installer,/,surface-drivers,installer,}
        fi
        return
    fi
    if [[ $role == installer && $YUOS_PLATFORM == "aarch64-qualcomm" ]]; then
        mode=(--board-tools)
    fi
    identity=$(python3 "$PROJECT_DIR/scripts/platform_kernels.py" "$YUOS_PLATFORM" "${mode[@]}" --describe) || return 1
    read -r architecture PLATFORM_RELEASE PLATFORM_BOOT_ARGS <<<"$identity"
    if [[ $architecture != "$DEB_ARCH" ]]; then
        echo "error: $YUOS_PLATFORM requires $architecture, not $DEB_ARCH" >&2
        return 1
    fi
    if [[ $YUOS_PLATFORM == aarch64-apple && $role == installer ]]; then
        echo "error: Apple Silicon needs existing Asahi provisioning; use the live media and separate Asahi boot assets" >&2
        return 1
    fi
    if [[ $role == installer && ,$ISO_FEATURES, == *,installer,* ]]; then
        ISO_FEATURES=${ISO_FEATURES/,installer,/,kernel-platform,installer,}
    else
        ISO_FEATURES="$ISO_FEATURES,kernel-platform"
    fi
    PLATFORM_SUFFIX="-$YUOS_PLATFORM"
}

select_iso_kernel() {
    if [[ -n $PLATFORM_RELEASE ]]; then
        KERNEL="$ROOTFS/boot/vmlinuz-$PLATFORM_RELEASE"
    else
        KERNEL=$(find "$ROOTFS/boot" -maxdepth 1 -name 'vmlinuz-*' | sort -V | tail -1)
    fi
    KERNEL_VERSION=${KERNEL##*/vmlinuz-}
    INITRD="$ROOTFS/boot/initrd.img-$KERNEL_VERSION"
    if [[ ! -s $KERNEL || ! -s $INITRD ]]; then
        echo "error: matching kernel and initramfs not found in $ROOTFS/boot" >&2
        return 1
    fi
    echo ":: kernel: $KERNEL"
    echo ":: initrd: $INITRD"
}

finalize_iso_platform() {
    local boot_args=$PLATFORM_BOOT_ARGS
    if [[ ${1:-live} == installer && ,$ISO_FEATURES, == *,desktop,* ]]; then
        # Calamares uses tty1 on the USB. Keep greetd enabled on the target.
        boot_args="${boot_args:+$boot_args }systemd.mask=greetd.service"
    fi
    if [[ ${1:-live} == installer && ${YUOS_PLATFORM:-} == aarch64-qualcomm ]]; then
        boot_args="$boot_args noresume nohibernate"
    fi
    if [[ -n $boot_args ]]; then
        sed -i "s|boot=live components|boot=live components $boot_args|" "$ISO_BUILD/boot/grub/grub.cfg"
    fi
    if [[ ${YUOS_PLATFORM:-} == aarch64-n1x ]]; then
        # Boot verbosely: with deferred console takeover the screen keeps the firmware logo until a driver draws.
        source "$PROJECT_DIR/rootfs/features/kernel-platform/n1x/n1x-boot.sh"
        local label="Yu OS Live"
        [[ ${1:-live} != installer ]] || label="Install Yu OS"
        N1X_MENU="$label|$boot_args
$label (debug)|$boot_args debug
$label (N1x firmware framebuffer)|$boot_args $yuos_n1x_no_gpu"
        [[ ${1:-live} != installer ]] || N1X_MENU+=$'\n'"Try Yu OS Live (skip installer)|$boot_args systemd.unit=multi-user.target"
    fi
    if [[ ${YUOS_PLATFORM:-} == aarch64-apple ]]; then
        install -d "$ISO_BUILD/asahi"
        cp -a "$ROOTFS/usr/lib/yuos/asahi/." "$ISO_BUILD/asahi/"
    fi
}

# Write $ISO_BUILD to a bootable ISO.
write_iso() {
    local output=$1 product=$2 volume=$3
    if [[ ${YUOS_PLATFORM:-} == aarch64-n1x ]]; then
        write_n1x_iso "$output" "$volume"
        return
    fi
    echo ":: building $ARCH ISO via grub-mkrescue"
    grub-mkrescue --output="$output" --product-name="$product" "$ISO_BUILD" -iso-level 3 -- -volid "$volume"
}

# The Surface Laptop Ultra's firmware enforces memory protection that GRUB 2.12 faults on before it draws
# anything, so N1x media start with systemd-boot. It reads FAT alone, so the kernel and initramfs move into
# its partition; live-boot looks for the squashfs on the ISO file system as before.
write_n1x_iso() {
    local output=$1 volume=$2 boot="$ISO_BUILD.boot" image="$ISO_BUILD.esp" number=1 title args
    echo ":: building $ARCH ISO with systemd-boot"
    rm -rf "$boot" "$image"
    install -D "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootaa64.efi" "$boot/EFI/BOOT/BOOTAA64.EFI"
    install -d "$boot/loader/entries" "$boot/yuos"
    mv "$ISO_BUILD"/live/{vmlinuz,initrd.img} "$boot/yuos/"
    rm -r "$ISO_BUILD/boot"
    printf 'timeout 10\ndefault 1.conf\n' >"$boot/loader/loader.conf"
    while IFS='|' read -r title args; do
        cat >"$boot/loader/entries/$number.conf" <<EOF
title $title
sort-key $number
linux /yuos/vmlinuz
initrd /yuos/initrd.img
options boot=live components $args
EOF
        number=$((number + 1))
    done <<<"$N1X_MENU"
    truncate -s "$(($(du -sm "$boot" | cut -f1) + 16))M" "$image"
    mformat -i "$image" -F -v YUOS_BOOT ::
    mcopy -s -i "$image" "$boot"/* ::
    xorriso -as mkisofs -iso-level 3 -V "$volume" -o "$output" \
        -append_partition 2 0xef "$image" -appended_part_as_gpt \
        -e --interval:appended_partition_2:all:: -no-emul-boot "$ISO_BUILD"
    rm -rf "$boot" "$image"
}
