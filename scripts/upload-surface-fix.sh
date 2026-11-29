#!/usr/bin/env bash
# Upload the locally built yuos-desktop .deb and repair script to GitHub Release
# v0.1.0 so the target Surface can install the desktop in one command.

set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEB="$(ls -t "$PROJECT_DIR"/build/debs/yuos-desktop_*_amd64.deb 2>/dev/null | head -1 || true)"
if [ -z "$DEB" ] || [ ! -f "$DEB" ]; then
    echo "error: no build/debs/yuos-desktop_*_amd64.deb found in $PROJECT_DIR" >&2
    exit 1
fi

cp -f "$DEB" /tmp/desktop.deb
cp -f "$PROJECT_DIR/scripts/fix.sh" /tmp/fix.sh

if gh release view v0.1.0 --repo xiaoyu-work/Yu-OS >/dev/null 2>&1; then
    gh release upload v0.1.0 /tmp/desktop.deb /tmp/fix.sh --repo xiaoyu-work/Yu-OS --clobber
else
    gh release create v0.1.0 /tmp/desktop.deb /tmp/fix.sh \
        --repo xiaoyu-work/Yu-OS \
        --title "Yu OS 0.1.0 Desktop" \
        --notes "Yu OS desktop package and Surface installer repair script"
fi
rm -f /tmp/desktop.deb /tmp/fix.sh

echo ""
echo ":: Upload complete! Run this on the Surface (in Ctrl+Alt+F9):"
echo "   1) nmtui   (connect to Wi-Fi)"
echo "   2) curl -sL https://xiaoyu-work.github.io/Yu-OS/install/fix | bash"
