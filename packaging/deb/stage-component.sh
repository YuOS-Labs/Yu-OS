#!/usr/bin/env bash
# packaging/deb/stage-component.sh — write one OS package's system component
# manifest into its existing staging root.
#
# Usage: stage-component.sh <package-stage> <package>
#
# The manifest only names the component. It grants nothing: a reader must still
# check that the installed file is root-owned and belongs to that package.

set -euo pipefail

fail() {
    echo "error: $*" >&2
    exit 1
}

if [ $# -ne 2 ]; then
    echo "usage: $0 <package-stage> <package>" >&2
    exit 2
fi

stage="$1"
package="$2"
case "$package" in
    yuos-core) component=core ;;
    yuos-base) component=base ;;
    yuos-desktop|yuos-desktop-ubuntu) component=desktop ;;
    *) fail "unknown component package: '$package'" ;;
esac

# Keep relative names from being read as options or test operators.
case "$stage" in
    "") fail "package staging root is empty" ;;
    /*) ;;
    *) stage="./$stage" ;;
esac
while [ "$stage" != "${stage%/}" ]; do stage="${stage%/}"; done
[ -n "$stage" ] || fail "refusing to stage into the filesystem root"
# A final `.` or `..` would hide a link from the test below.
case "${stage##*/}" in
    .|..) fail "package staging root must end in a directory name: $stage" ;;
esac
[ ! -L "$stage" ] || fail "package staging root is a symbolic link: $stage"
[ -d "$stage" ] || fail "package staging root not found: $stage"
[ ! "$stage" -ef / ] || fail "refusing to stage into the filesystem root"

# Check everything before changing anything.
dest="$stage"
for name in usr lib yuos system-components.d; do
    dest="$dest/$name"
    if [ -L "$dest" ] || { [ -e "$dest" ] && [ ! -d "$dest" ]; }; then
        fail "not a real directory: $dest"
    fi
done
# A glob cannot tell an unreadable directory from an empty one.
if [ -d "$dest" ]; then
    ls -A -- "$dest" >/dev/null || fail "cannot list component manifests: $dest"
fi
shopt -s nullglob dotglob
owned=()
for entry in "$dest"/*; do
    case "${entry##*/}" in
        yuos-core.json|yuos-base.json|yuos-desktop.json|yuos-desktop-ubuntu.json) ;;
        *) fail "unexpected component manifest: $entry" ;;
    esac
    if [ -L "$entry" ] || [ ! -f "$entry" ]; then
        fail "component manifest is not a regular file: $entry"
    fi
    owned+=("$entry")
done

dest="$stage"
for name in usr lib yuos system-components.d; do
    dest="$dest/$name"
    [ -d "$dest" ] || mkdir -m 0755 -- "$dest"
done

# The Ubuntu stage is a copy of the Debian one, so drop the copied manifest.
# Unlinking before an exclusive create also leaves any hard-linked source alone.
[ "${#owned[@]}" -eq 0 ] || rm -f -- "${owned[@]}"
manifest="$dest/$package.json"
set -o noclobber
printf '{"schema":1,"component":"%s","package":"%s"}\n' "$component" "$package" > "$manifest"
chmod 0644 -- "$manifest"
