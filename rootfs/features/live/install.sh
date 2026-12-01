#!/usr/bin/env bash
# rootfs/features/live/install.sh — Live media tweaks.
#
# What we DO:
#  - Enable NetworkManager so the live system gets a network on boot.
#  - Install openssh-server (via packages.txt) but DO NOT enable it.
#    Live-config creates a default user with a known password ("user"/"live"
#    by default), so auto-starting ssh on a public network would expose a
#    known-credential login. Users opt in with `systemctl enable --now ssh`.
#  - Configure tty1 autologin for the live-config "user" account so headless
#    boots (qemu -nographic, USB keyboard) reach a shell without a password
#    prompt.
#  - Set the hostname to `yuos-live` so terminals / mDNS announce as
#    something recognisable.
#  - Install Yu OS branding in /etc/issue (pre-login) and /etc/motd
#    (post-login).
#  - Suppress `apt-daily.timer` / `apt-daily-upgrade.timer` while booted
#    from the live medium — they have nothing useful to do on a
#    read-only squashfs and waste bandwidth. Drops are conditional on
#    `/run/live/medium` existing, so the timers re-enable themselves
#    after Calamares installs to disk.
#
# What we DON'T do:
#  - Create the live user (live-config does this at boot via the
#    `boot=live components` kernel cmdline).
#  - Touch /etc/sudoers (live-config configures passwordless sudo for the
#    live user only).
#  - Pack the rootfs into a bootable ISO — that's the iso-build step,
#    which is deliberately deferred.
#
# Inherited from environment: ROOTFS.

set -euo pipefail

# -----------------------------------------------------------------------------
# Network + ssh.
# -----------------------------------------------------------------------------

# Enable NetworkManager.
mkdir -p "$ROOTFS/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/NetworkManager.service \
    "$ROOTFS/etc/systemd/system/multi-user.target.wants/NetworkManager.service"

# -----------------------------------------------------------------------------
# Console autologin (text-mode boot or graphical session fallback).
# -----------------------------------------------------------------------------

# Auto-login on tty1. live-config defaults the live user to username "user".
mkdir -p "$ROOTFS/etc/systemd/system/getty@tty1.service.d"
cat > "$ROOTFS/etc/systemd/system/getty@tty1.service.d/autologin.conf" <<'EOF'
[Unit]
After=live-config.service

[Service]
ExecStartPre=-/bin/sh -c 'id -u user >/dev/null 2>&1 || useradd -m -u 1000 -G sudo -s /bin/bash user; printf "user:live\n" | chpasswd'
ExecStart=
ExecStart=-/sbin/agetty --autologin user --noclear %I $TERM
EOF

# -----------------------------------------------------------------------------
# Hostname + login banners.
# -----------------------------------------------------------------------------

for path in etc/issue etc/motd; do
    if [ -e "$ROOTFS/$path" ]; then
        cp -a "$ROOTFS/$path" "$ROOTFS/$path.yuos-installed"
    fi
done

echo "yuos-live" > "$ROOTFS/etc/hostname"
cat > "$ROOTFS/etc/hosts" <<'EOF'
127.0.0.1	localhost
127.0.1.1	yuos-live yuos
::1		localhost ip6-localhost ip6-loopback
ff02::1		ip6-allnodes
ff02::2		ip6-allrouters
EOF

cat > "$ROOTFS/etc/issue" <<'EOF'

  Welcome to Yu OS Live — \n \l

  Default credentials: user / live
  The Yu OS frosted-glass installer starts automatically on tty1.

EOF

cat > "$ROOTFS/etc/motd" <<'EOF'

  Yu OS Live — running from memory.
  Changes are not preserved. Switch to tty1 to install Yu OS permanently.

EOF

# -----------------------------------------------------------------------------
# Skip background apt while booted from live medium.
# -----------------------------------------------------------------------------
#
# `live-boot` mounts the live medium at /run/live/medium for the duration
# of the live session. We gate the apt timers on its NON-existence so
# they stay disabled on the live ISO and re-enable themselves once
# Calamares installs to disk and /run/live/medium is gone.

for timer in apt-daily.timer apt-daily-upgrade.timer; do
    dropin="$ROOTFS/etc/systemd/system/${timer}.d"
    mkdir -p "$dropin"
    cat > "$dropin/skip-on-live.conf" <<'EOF'
[Unit]
ConditionPathExists=!/run/live/medium
EOF
done

echo "  :: NetworkManager enabled, tty1 autologin configured"
echo "  :: hostname=yuos-live, /etc/issue + /etc/motd installed"
echo "  :: apt-daily / apt-daily-upgrade skipped while on live medium"
echo "  :: ssh installed but NOT enabled (run 'systemctl enable --now ssh' to expose it)"
