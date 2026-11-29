#!/usr/bin/env bash
# rootfs/features/base/install.sh — Node.js, Python packages, version
# injection, runtime directories, and login-time profile sourcing.
#
# Invoked by rootfs/build.sh after the base packages.txt has been apt-installed.
# Inherited from environment: ROOTFS, PROJECT_DIR, YUOS_VERSION.

set -euo pipefail

source "$PROJECT_DIR/scripts/lib/chroot-apt.sh"

# Install Node.js 24 (required by yu apps).
NODE_MAJOR=24
echo "  :: installing Node.js $NODE_MAJOR"
if ! chroot "$ROOTFS" bash -c 'command -v curl >/dev/null && command -v gpg >/dev/null'; then
    ensure_rootfs_apt_lists "$ROOTFS" -qq
    DEBIAN_FRONTEND=noninteractive chroot "$ROOTFS" apt-get -o Dpkg::Use-Pty=0 \
        install -y --no-install-recommends ca-certificates curl gnupg < /dev/null
fi
chroot "$ROOTFS" bash -c "
    set -euo pipefail
    install -d -m 0755 /etc/apt/keyrings
    curl -fsSL https://deb.nodesource.com/gpgkey/nodesource-repo.gpg.key | gpg --dearmor --yes -o /etc/apt/keyrings/nodesource.gpg
    chmod 0644 /etc/apt/keyrings/nodesource.gpg
    echo \"deb [signed-by=/etc/apt/keyrings/nodesource.gpg] https://deb.nodesource.com/node_${NODE_MAJOR}.x nodistro main\" > /etc/apt/sources.list.d/nodesource.list
"
ensure_rootfs_apt_lists "$ROOTFS" -qq
chroot "$ROOTFS" bash -c '
    set -euo pipefail
    DEBIAN_FRONTEND=noninteractive apt-get -o Dpkg::Use-Pty=0 install -y --no-install-recommends nodejs < /dev/null
    corepack enable
    corepack prepare pnpm@latest --activate
    npm install -g --no-audit --no-fund typescript tsx
    command -v node >/dev/null
    command -v npm >/dev/null
    command -v pnpm >/dev/null
    command -v tsc >/dev/null
    command -v tsx >/dev/null
    apt-get clean
'

# Install Python packages used by yu apps that are not available via apt.
echo "  :: installing Python packages"
chroot "$ROOTFS" pip3 install --break-system-packages --no-cache-dir \
    pymupdf python-docx openpyxl python-pptx pyyaml

# Inject version from Cargo.toml into runtime files (overlay was already
# applied by build.sh before features ran). The system overlay no longer
# ships /etc/yuos/config.json — agent config lives under
# ~/.config/yuos/config.json per user, defaults come from Rust.
echo "  :: injecting version $YUOS_VERSION"
sed -i "s/YUOS_VERSION=\".*\"/YUOS_VERSION=\"$YUOS_VERSION\"/" "$ROOTFS/etc/yuos/profile.sh"
sed -i "s/@YUOS_VERSION@/$YUOS_VERSION/g" \
    "$ROOTFS/etc/os-release" \
    "$ROOTFS/usr/lib/os-release" \
    "$ROOTFS/etc/issue" \
    "$ROOTFS/etc/issue.net"

# Runtime directories.
mkdir -p "$ROOTFS/var/lib/yuos"

# Source YU profile on every interactive login.
if ! grep -q 'yuos/profile.sh' "$ROOTFS/etc/bash.bashrc" 2>/dev/null; then
    echo '[ -f /etc/yuos/profile.sh ] && . /etc/yuos/profile.sh' >> "$ROOTFS/etc/bash.bashrc"
fi
