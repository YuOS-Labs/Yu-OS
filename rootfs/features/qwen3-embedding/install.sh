#!/usr/bin/env bash
# Bundle the validated Qwen3 GGUF embedding model and llama.cpp engine into the rootfs.

set -euo pipefail

source "$PROJECT_DIR/scripts/lib/arch.sh"

qwen3_llama_supported() {
    case "$DEB_ARCH" in
        amd64|arm64)
            return 0
            ;;
        *)
            return 1
            ;;
    esac
}

LLAMA_CPP_VERSION="$(
    sed -n 's/^pub const LLAMA_CPP_KNOWN_GOOD_VERSION: &str = "\(.*\)";/\1/p' \
        "$PROJECT_DIR/core/src/engine_pkg/mod.rs" | head -1
)"
if [ -z "$LLAMA_CPP_VERSION" ]; then
    echo "error: missing validated llama-cpp version" >&2
    exit 1
fi

if ! qwen3_llama_supported && [ "${YUOS_QWEN3_SKIP_ENGINE:-0}" != "1" ]; then
    echo "  :: skipping qwen3-embedding on $DEB_ARCH: $LLAMA_CPP_VERSION has no Linux $DEB_ARCH release asset"
    echo "     set YUOS_QWEN3_SKIP_ENGINE=1 to install the model file without an engine runtime"
    exit 0
fi

"$PROJECT_DIR/scripts/download-qwen3-embedding-model.sh" --rootfs "$ROOTFS"

if [ "${YUOS_QWEN3_SKIP_ENGINE:-0}" != "1" ]; then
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

    if chroot "$ROOTFS" /usr/bin/env YUOS_DATA_DIR=/var/lib/yuos /usr/local/bin/yu engine list llama-cpp \
        | grep -q "\"active\":\"$LLAMA_CPP_VERSION\""; then
        echo "  :: llama-cpp $LLAMA_CPP_VERSION already active"
    else
        echo "  :: installing llama-cpp $LLAMA_CPP_VERSION"
        chroot "$ROOTFS" /usr/bin/env YUOS_DATA_DIR=/var/lib/yuos GITHUB_TOKEN="${GITHUB_TOKEN:-}" /usr/local/bin/yu engine update llama-cpp --to "$LLAMA_CPP_VERSION"
    fi

    cleanup_mounts
    trap - EXIT
fi
