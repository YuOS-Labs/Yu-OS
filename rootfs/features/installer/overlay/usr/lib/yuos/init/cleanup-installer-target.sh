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
restore_or_remove /etc/hostname

if id -u user >/dev/null 2>&1; then
    userdel -r user 2>/dev/null || true
fi

chown 0:0 /
chmod 0755 / /etc /usr /usr/bin /usr/sbin /usr/lib /usr/local /usr/local/bin /var /var/lib
for dir in /etc/yuos /usr/lib/yuos /var/lib/yuos /var/lib/yuos-security; do
    [ -d "$dir" ] && chmod -R go-w "$dir"
done

if [ -x /usr/libexec/yuos-oobe ]; then
    if [ -f /etc/greetd/yuos-desktop.toml ] && ! awk -F: '$3 >= 1000 && $3 < 60000 { found = 1 } END { exit !found }' /etc/passwd; then
        install -Dm0644 /dev/null /etc/yuos/local-desktop-setup
    else
        install -Dm0644 /dev/null /etc/yuos/first-run
    fi
    install -d /etc/systemd/system/multi-user.target.wants
    ln -sfn /usr/lib/systemd/system/yuos-driver-online.service \
        /etc/systemd/system/multi-user.target.wants/yuos-driver-online.service
fi

rm -f \
    /etc/profile.d/yuos-installer.sh \
    /etc/yuos/installer-xstartup \
    /etc/sudoers.d/yuos-installer \
    /etc/systemd/system/apt-daily.timer.d/skip-on-live.conf \
    /etc/systemd/system/apt-daily-upgrade.timer.d/skip-on-live.conf
rmdir /etc/systemd/system/apt-daily.timer.d 2>/dev/null || true
rmdir /etc/systemd/system/apt-daily-upgrade.timer.d 2>/dev/null || true

rm -rf /etc/calamares
rm -f \
    /usr/share/applications/calamares.desktop \
    /usr/share/applications/io.calamares.calamares.desktop

rm -f /usr/lib/yuos/init/cleanup-installer-target.sh
