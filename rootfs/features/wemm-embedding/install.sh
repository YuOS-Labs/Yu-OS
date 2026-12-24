#!/usr/bin/env bash
# Bundle the WeMM embedding model and llama.cpp engine into the rootfs.

set -euo pipefail

source "$PROJECT_DIR/scripts/lib/arch.sh"

case "$DEB_ARCH" in
    amd64|arm64) ;;
    *)
        echo "  :: skipping wemm-embedding on $DEB_ARCH: llama-cpp has no Linux $DEB_ARCH release asset"
        exit 0
        ;;
esac

MOUNTED_BY_US=()
cleanup_mounts() {
    local mp
    for (( idx=${#MOUNTED_BY_US[@]}-1 ; idx>=0 ; idx-- )); do
        mp="${MOUNTED_BY_US[$idx]}"
        umount "$mp" 2>/dev/null || umount -l "$mp" 2>/dev/null || true
    done
}
trap cleanup_mounts EXIT

for mp in proc sys dev dev/pts; do
    mkdir -p "$ROOTFS/$mp"
done
if ! mountpoint -q "$ROOTFS/proc"; then
    mount --bind /proc "$ROOTFS/proc"
    MOUNTED_BY_US+=("$ROOTFS/proc")
fi
if ! mountpoint -q "$ROOTFS/sys"; then
    mount --bind /sys "$ROOTFS/sys"
    MOUNTED_BY_US+=("$ROOTFS/sys")
fi
if ! mountpoint -q "$ROOTFS/dev"; then
    mount --bind /dev "$ROOTFS/dev"
    MOUNTED_BY_US+=("$ROOTFS/dev")
fi
if ! mountpoint -q "$ROOTFS/dev/pts"; then
    mount --bind /dev/pts "$ROOTFS/dev/pts"
    MOUNTED_BY_US+=("$ROOTFS/dev/pts")
fi
for mp in proc sys dev; do
    mountpoint -q "$ROOTFS/$mp" && mount --make-rprivate "$ROOTFS/$mp" || true
done
if [ -e /etc/resolv.conf ]; then
    cp -L /etc/resolv.conf "$ROOTFS/etc/resolv.conf"
fi

echo "  :: installing wemm-embedding-omni-0.9b and llama-cpp"
# Model downloads go to the user store, which would be root's home here.
chroot "$ROOTFS" /usr/bin/env YUOS_DATA_DIR=/var/lib/yuos YUOS_USER_DATA_DIR=/var/lib/yuos \
    /usr/local/bin/yu model download wemm-embedding-omni-0.9b

cleanup_mounts
trap - EXIT
