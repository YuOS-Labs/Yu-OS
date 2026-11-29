#!/usr/bin/env bash
set -euo pipefail

source "$PROJECT_DIR/scripts/lib/chroot-apt.sh"
work=$(mktemp -d "$ROOTFS/tmp/yuos-radio.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
chmod 0755 "$work"
python3 "$PROJECT_DIR/scripts/qualcomm_radio.py" --cache "$work/cache" --output "$work"
inside=${work#"$ROOTFS"}
ensure_rootfs_apt_lists "$ROOTFS" -qq
chroot "$ROOTFS" env DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 \
    install -y --no-install-recommends "$inside/yuos-qualcomm-radio_1-1_all.deb" </dev/null
chroot "$ROOTFS" apt-get clean
systemctl --root="$ROOTFS" enable yuos-radio-board-data.service
