#!/bin/sh
set -eu

restore_or_remove() {
    target="$1"
    backup="${target}.yuos-installed"
    if [ -e "$backup" ]; then
        mv -f "$backup" "$target"
    else
        rm -f "$target"
    fi
}

rm -f /etc/systemd/system/getty@tty1.service.d/autologin.conf
rmdir /etc/systemd/system/getty@tty1.service.d 2>/dev/null || true

restore_or_remove /etc/issue
restore_or_remove /etc/motd
rm -f /etc/hostname.yuos-installed
echo "yuos" > /etc/hostname
cat > /etc/hosts <<'EOF'
127.0.0.1	localhost
127.0.1.1	yuos
::1		localhost ip6-localhost ip6-loopback
ff02::1		ip6-allnodes
ff02::2		ip6-allrouters
EOF

if id -u user >/dev/null 2>&1; then
    userdel -r user 2>/dev/null || true
fi

chown 0:0 /
chmod 0755 / /var
chmod -R go-w /etc /usr /var/lib

if [ -x /usr/libexec/yuos-oobe ]; then
    if [ -f /etc/greetd/yuos-desktop.toml ] && ! awk -F: '$3 >= 1000 && $3 < 60000 { found = 1 } END { exit !found }' /etc/passwd; then
        install -Dm0644 /dev/null /etc/yuos/local-desktop-setup
    else
        install -Dm0644 /dev/null /etc/yuos/first-run
    fi
    install -d /etc/systemd/system/multi-user.target.wants
    ln -sfn /usr/lib/systemd/system/yuos-driver-online.service \
        /etc/systemd/system/multi-user.target.wants/yuos-driver-online.service
    ln -sfn /usr/lib/systemd/system/yuos-flatpak-defaults.service \
        /etc/systemd/system/multi-user.target.wants/yuos-flatpak-defaults.service
fi

rm -f \
    /etc/profile.d/yuos-installer.sh \
    /usr/libexec/yuos-installer \
    /etc/sudoers.d/yuos-installer \
    /etc/systemd/system/apt-daily.timer.d/skip-on-live.conf \
    /etc/systemd/system/apt-daily-upgrade.timer.d/skip-on-live.conf
rmdir /etc/systemd/system/apt-daily.timer.d 2>/dev/null || true
rmdir /etc/systemd/system/apt-daily-upgrade.timer.d 2>/dev/null || true

rm -f /usr/lib/yuos/init/cleanup-installer-target.sh
