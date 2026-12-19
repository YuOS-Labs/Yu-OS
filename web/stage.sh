#!/usr/bin/env bash
# Stage the static website with its fonts and the shared brand assets for Pages composition.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${1:?usage: web/stage.sh OUTPUT_DIR}"

mkdir -p "$out/assets" "$out/install" "$out/account" "$out/sdk"
sha="$(git -C "$root" rev-parse --short HEAD)"
# The Yu cloud address comes from the YUOS_CLOUD_SERVER secret, not the tree.
for page in index.html install/index.html account/index.html; do
    sed -e "s/@@GIT_SHA@@/$sha/g" -e "s#@@CLOUD_SERVER@@#${YUOS_CLOUD_SERVER:-}#g" \
        "$root/web/$page" > "$out/$page"
done
cp "$root/web/style.css" "$root/web/app.js" "$out/"
cp "$root/web/install/install.js" "$out/install/"
cp "$root/web/account/account.js" "$out/account/"
cp -R "$root/web/fonts" "$out/"
cp -R "$root/assets/brand" "$out/assets/"
for sdk_file in quickstart.html api.html reference.html linux-app-integration.html docs.css docs.js llms.txt; do
    cp "$root/yuos-sdk/$sdk_file" "$out/sdk/$sdk_file"
done
cp "$root/yuos-sdk/quickstart.html" "$out/sdk/index.html"
