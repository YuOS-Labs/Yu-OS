#!/usr/bin/env bash
# Shared APT index deduplication for chroot rootfs builds.
#
# Re-running `apt-get update` and wiping `/var/lib/apt/lists/*` after every
# feature re-downloads the entire Debian archive index a dozen times per image
# build. Fingerprint the rootfs's APT sources, preferences and keyrings so
# `apt-get update` runs only on first use or when repository configuration
# changes; `rootfs/build.sh` clears `/var/lib/apt/lists/*` once at the end.

rootfs_apt_fingerprint() {
    local root="${1:?rootfs path required}"
    local candidates=() path
    for path in \
        "$root/etc/apt/sources.list" \
        "$root/etc/apt/sources.list.d" \
        "$root/etc/apt/preferences" \
        "$root/etc/apt/preferences.d" \
        "$root/etc/apt/trusted.gpg" \
        "$root/etc/apt/trusted.gpg.d" \
        "$root/usr/share/keyrings" \
        "$root/etc/apt/keyrings"; do
        [ -e "$path" ] || [ -L "$path" ] || continue
        candidates+=("$path")
    done
    if [ "${#candidates[@]}" -eq 0 ]; then
        printf 'empty\n'
        return 0
    fi
    { find "${candidates[@]}" -maxdepth 2 \( -type f -o -type l \) 2>/dev/null || true; } \
        | LC_ALL=C sort \
        | while IFS= read -r file; do
            printf '%s\0' "${file#"$root"}"
            sha256sum "$file" 2>/dev/null || true
        done \
        | sha256sum | awk '{print $1}'
}

rootfs_apt_lists_populated() {
    local root="${1:?rootfs path required}"
    compgen -G "$root/var/lib/apt/lists/*Release*" >/dev/null
}

ensure_rootfs_apt_lists() {
    local root="${1:?rootfs path required}"
    shift
    local stamp="$root/var/cache/apt/.yuos-lists-fingerprint"
    local current
    current="$(rootfs_apt_fingerprint "$root")"
    if rootfs_apt_lists_populated "$root" && [ -f "$stamp" ] \
        && [ "$(cat "$stamp" 2>/dev/null || true)" = "$current" ]; then
        return 0
    fi
    if declare -F chroot_apt_get >/dev/null 2>&1 && [ "$root" = "${ROOTFS:-}" ]; then
        chroot_apt_get update "$@" || return $?
    else
        DEBIAN_FRONTEND=noninteractive \
            chroot "$root" apt-get -o Dpkg::Use-Pty=0 update "$@" < /dev/null || return $?
    fi
    mkdir -p "$(dirname "$stamp")"
    printf '%s\n' "$(rootfs_apt_fingerprint "$root")" > "$stamp"
}
