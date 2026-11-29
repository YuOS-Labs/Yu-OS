#!/usr/bin/env bash
# Repair an installed Surface / laptop system whose yuos-desktop package was
# removed by the unpinned backports transaction in an earlier ISO build.

set -euo pipefail
umask 022

echo ":: [1/5] configuring apt backports pins"
rm -f /etc/apt/sources.list.d/yuos.list
mkdir -p /etc/apt/preferences.d
cat > /etc/apt/preferences.d/90-backports-hardware-enablement <<'EOF'
Package: linux-image-* linux-headers-* linux-image-amd64 linux-image-arm64 linux-headers-amd64 linux-headers-arm64
Pin: release a=trixie-backports
Pin-Priority: 600

Package: firmware-* *-firmware intel-microcode amd64-microcode
Pin: release a=trixie-backports
Pin-Priority: 600

Package: mesa-* libgl1* libglx-mesa0 libegl-mesa0 libegl1 libgles2 libgbm1 libglapi-mesa libdrm* libvulkan1 vulkan-* *-va-driver* intel-media-va-driver* gstreamer1.0-vaapi
Pin: release a=trixie-backports
Pin-Priority: 600

Package: wayland-protocols libwayland* libxkbcommon* libxkbregistry* pipewire* libpipewire* libspa* wireplumber* libwireplumber* alsa-ucm-conf libcamera* gstreamer1.0-libcamera libdw* libelf*
Pin: release a=trixie-backports
Pin-Priority: 600
EOF

echo ":: [2/5] downloading yuos-desktop package"
curl --proto '=https' --proto-redir '=https' -fL \
    "https://github.com/xiaoyu-work/Yu-OS/releases/download/v0.1.0/desktop.deb" \
    -o /tmp/desktop.deb

echo ":: [3/5] installing yuos-desktop and backports audio/wayland dependencies"
rm -rf /var/lib/yuos/security /var/lib/yuos-security
DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 update
DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 install -y \
    --no-install-recommends --allow-downgrades /tmp/desktop.deb
rm -f /tmp/desktop.deb

echo ":: [4/5] signing local release manifests and normalizing permissions"
gnupg_tmp="$(mktemp -d /tmp/yuos-local-gpg.XXXXXX)"
cleanup() {
    gpgconf --homedir "$gnupg_tmp" --kill all >/dev/null 2>&1 || true
    rm -rf "$gnupg_tmp"
}
trap cleanup EXIT
chmod 0700 "$gnupg_tmp"
export GNUPGHOME="$gnupg_tmp"
gpg --batch --quiet --passphrase '' --quick-generate-key \
    'Yu OS Local Build <local@yuos.invalid>' default default never >/dev/null 2>&1
key_id="$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')"
install -d -m 0755 /etc/yuos/trust/release.d
gpg --batch --export "$key_id" > /etc/yuos/trust/release.d/local-release.gpg
chmod 0644 /etc/yuos/trust/release.d/local-release.gpg
rm -rf /var/lib/yuos/security /var/lib/yuos-security
for pkg in yuos-framework yuos-base yuos-agent yuos-desktop; do
    manifest="/usr/lib/yuos/release-security/$pkg/manifest.json"
    [ -f "$manifest" ] || continue
    ver="$(dpkg-query -W -f='${Version}' "$pkg" 2>/dev/null || true)"
    [ -n "$ver" ] || continue
    rm -f "$manifest.asc"
    gpg --batch --yes --armor --detach-sign --local-user "$key_id" --output "$manifest.asc" "$manifest"
    chmod 0644 "$manifest.asc"
    /usr/lib/yuos/bin/yuos-security-floor commit \
        --root / \
        --package "$pkg" \
        --version "$ver" \
        --manifest "$manifest" \
        --signature "$manifest.asc" \
        --reason "$pkg local build sign" >/dev/null
done

chown 0:0 /
chmod 0755 / /var
chmod -R go-w /etc /usr /var/lib

while IFS=: read -r username _ uid _; do
    if [ "$uid" -ge 1000 ] && [ "$uid" -lt 60000 ]; then
        pkill -KILL -u "$username" 2>/dev/null || true
        userdel -rf "$username" 2>/dev/null || true
    fi
done < /etc/passwd

rm -f /etc/yuos/first-run
install -Dm0644 /dev/null /etc/yuos/local-desktop-setup
install -d -m 0755 /etc/X11
printf '/usr/sbin/greetd\n' > /etc/X11/default-display-manager
chmod 0644 /etc/X11/default-display-manager
ln -sf /usr/lib/systemd/system/greetd.service /etc/systemd/system/display-manager.service
ln -sf /usr/lib/systemd/system/graphical.target /etc/systemd/system/default.target

echo ":: [5/5] starting Yu OS desktop OOBE"
systemctl daemon-reload
systemctl restart yuosd greetd
