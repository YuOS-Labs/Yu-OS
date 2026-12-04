#!/usr/bin/env bash
# Merge locally built packages with the latest candidates from the existing
# signed repository. A local package replaces its candidate only when it is
# strictly newer in Debian version order.

set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
EXISTING_APT_REPO_URL="${EXISTING_APT_REPO_URL:?set EXISTING_APT_REPO_URL}"
APT_PUBLIC_KEYRING="${APT_PUBLIC_KEYRING:?set APT_PUBLIC_KEYRING}"
SUITE="${SUITE:-trixie}"
DEBS_DIR="${DEBS_DIR:-build/debs}"
PREVIOUS_RELEASE_SECURITY_DIR="${YUOS_PREVIOUS_RELEASE_SECURITY_DIR:-build/release-security-previous}"

if [ ! -s "$APT_PUBLIC_KEYRING" ]; then
    echo "error: existing-repository keyring is missing: $APT_PUBLIC_KEYRING" >&2
    exit 1
fi
mkdir -p "$DEBS_DIR"
# Start from nothing: a marker left by an earlier run would misstate
# what the *published* repository currently guarantees.
rm -rf "$PREVIOUS_RELEASE_SECURITY_DIR"
mkdir -p "$PREVIOUS_RELEASE_SECURITY_DIR"

# The security epoch a package build carries, or 0 when it predates
# release-security metadata.
package_security_epoch() {
    local deb="$1" epoch
    epoch="$(dpkg-deb --field "$deb" XB-YuOS-Security-Epoch 2>/dev/null || true)"
    case "$epoch" in
        ''|*[!0-9]*) printf '0\n' ;;
        *) printf '%s\n' "$epoch" ;;
    esac
}

# package|file architecture|APT query architecture|APT package expression
targets=(
    "yuos-core|amd64|amd64|yuos-core:amd64"
    "yuos-core|arm64|arm64|yuos-core:arm64"
    "yuos-base|all|amd64|yuos-base"
    "yuos-desktop|amd64|amd64|yuos-desktop:amd64"
    "yuos-desktop|arm64|arm64|yuos-desktop:arm64"
    "yuos-desktop-ubuntu|amd64|amd64|yuos-desktop-ubuntu:amd64"
    "yuos-desktop-ubuntu|arm64|arm64|yuos-desktop-ubuntu:arm64"
)

inrelease_url="$EXISTING_APT_REPO_URL/dists/$SUITE/InRelease"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
declare -A prepared_arches=()

# Fetching the current repository state is a *security* step, not a
# convenience: what it returns decides whether this publication is
# allowed to regress anything. A transport failure therefore never
# degrades into "there is no repository yet". Only an authenticated,
# unambiguous 404 means first publication.
#
# Every request is cache-busting. A CDN or proxy that keeps serving a
# stale snapshot would otherwise hide a newer published version from
# the regression checks below and make a downgrade look legitimate.
YUOS_NO_CACHE=(
    -H 'Cache-Control: no-cache, no-store, max-age=0'
    -H 'Pragma: no-cache'
)
YUOS_FETCH_STATUS=000
YUOS_FETCH_RC=0

# Run curl and report *curl's* exit status. `if ! status="$(curl ...)"`
# leaves `$?` describing the `!`, not the command, so the diagnostics
# always claimed exit 0. Capture it explicitly instead; the fail-closed
# control flow is unchanged.
yuos_fetch() {
    local url="$1" out="$2"
    local body rc separator='?'
    case "$url" in *\?*) separator='&' ;; esac
    set +e
    body="$(curl -L -sS --fail-with-body -o "$out" -w '%{http_code}' \
        "${YUOS_NO_CACHE[@]}" "${url}${separator}cachebust=$(date -u +%s)-$$")"
    rc="$?"
    set -e
    YUOS_FETCH_STATUS="${body:-000}"
    YUOS_FETCH_RC="$rc"
    return "$rc"
}

if ! yuos_fetch "$inrelease_url" "$tmp/InRelease"; then
    case "$YUOS_FETCH_STATUS" in
        404)
            echo ":: no existing signed APT repository; starting a new package pool"
            : > "$PREVIOUS_RELEASE_SECURITY_DIR/.no-existing-repository"
            exit 0
            ;;
        *)
            echo "error: could not read the existing APT repository (curl exit" >&2
            echo "       $YUOS_FETCH_RC, HTTP $YUOS_FETCH_STATUS): $inrelease_url" >&2
            echo "       Refusing to publish: a fetch failure is not evidence that" >&2
            echo "       the repository is empty." >&2
            exit 1
            ;;
    esac
fi
status="$YUOS_FETCH_STATUS"
if [ "$status" != "200" ]; then
    echo "error: existing APT repository returned HTTP $status: $inrelease_url" >&2
    exit 1
fi
if [ ! -s "$tmp/InRelease" ]; then
    echo "error: the existing InRelease is empty: $inrelease_url" >&2
    exit 1
fi

# The InRelease is clear-signed. Verify it before believing anything it
# says — including whether this repository has already established a
# release-security baseline.
if ! gpgv --keyring "$APT_PUBLIC_KEYRING" --output "$tmp/Release" \
    "$tmp/InRelease" >/dev/null 2>&1; then
    echo "error: the existing InRelease does not verify against $APT_PUBLIC_KEYRING" >&2
    exit 1
fi

# Check signed time fields, including expiry on an older index that still
# declares it.
"$PROJECT_DIR/packaging/apt-repo/check-index-freshness.py" "$tmp/Release"

prepare_arch() {
    local arch="$1"
    if [ "${prepared_arches[$arch]:-}" = "1" ]; then
        return
    fi

    local source_list="$tmp/source-${arch}.list"
    local lists_dir="$tmp/lists-${arch}"
    local cache_dir="$tmp/cache-${arch}"
    mkdir -p "$lists_dir/partial" "$cache_dir/archives/partial"
    printf 'deb [arch=%s signed-by=%s] %s %s main\n' \
        "$arch" "$APT_PUBLIC_KEYRING" "$EXISTING_APT_REPO_URL" "$SUITE" \
        > "$source_list"

    local apt_options=(
        -o "Dir::Etc::sourcelist=$source_list"
        -o "Dir::Etc::sourceparts=-"
        -o "Dir::State::lists=$lists_dir"
        -o "Dir::Cache=$cache_dir"
        -o "Dir::Cache::archives=$cache_dir/archives"
        -o "APT::Architecture=$arch"
        -o "APT::Architectures=$arch"
    )
    apt-get "${apt_options[@]}" update -qq
    prepared_arches[$arch]=1
}

shopt -s nullglob
for target in "${targets[@]}"; do
    IFS='|' read -r package file_arch query_arch query <<< "$target"
    prepare_arch "$query_arch"

    source_list="$tmp/source-${query_arch}.list"
    lists_dir="$tmp/lists-${query_arch}"
    cache_dir="$tmp/cache-${query_arch}"
    apt_options=(
        -o "Dir::Etc::sourcelist=$source_list"
        -o "Dir::Etc::sourceparts=-"
        -o "Dir::State::lists=$lists_dir"
        -o "Dir::Cache=$cache_dir"
        -o "Dir::Cache::archives=$cache_dir/archives"
        -o "APT::Architecture=$query_arch"
        -o "APT::Architectures=$query_arch"
    )
    candidate="$(
        apt-cache "${apt_options[@]}" policy "$query" \
            | awk '/^[[:space:]]*Candidate:/ { candidate=$2 } END { print candidate }'
    )"

    local_debs=("$DEBS_DIR/${package}_"*"_${file_arch}.deb")
    newest_local=""
    newest_local_version=""
    for deb in "${local_debs[@]}"; do
        if ! version="$(dpkg-deb --field "$deb" Version)"; then
            echo "error: cannot read package version from $deb" >&2
            exit 1
        fi
        if [ -z "$version" ]; then
            echo "error: package has no version: $deb" >&2
            exit 1
        fi
        if [ -z "$newest_local_version" ] \
            || dpkg --compare-versions "$version" gt "$newest_local_version"; then
            newest_local="$deb"
            newest_local_version="$version"
        fi
    done

    if [ -z "$candidate" ] || [ "$candidate" = "(none)" ]; then
        if [ -z "$newest_local" ]; then
            echo "  :: no existing or local $package package for $file_arch"
            continue
        fi
        for deb in "${local_debs[@]}"; do
            [ "$deb" = "$newest_local" ] || rm -f -- "$deb"
        done
        echo "  :: using newly built $package $newest_local_version for $file_arch (no existing candidate)"
        continue
    fi

    local_is_newer=0
    if [ -n "$newest_local" ] \
        && dpkg --compare-versions "$newest_local_version" gt "$candidate"; then
        local_is_newer=1
    fi

    if [ "$local_is_newer" = "1" ]; then
        for deb in "${local_debs[@]}"; do
            [ "$deb" = "$newest_local" ] || rm -f -- "$deb"
        done
        echo "  :: using newly built $package $newest_local_version for $file_arch; newer than signed candidate $candidate"
        continue
    fi

    if [ -n "$newest_local" ]; then
        echo "  :: ignoring local $package $newest_local_version for $file_arch; signed candidate $candidate is not older"
        rm -f -- "${local_debs[@]}"
    fi
    echo "  :: preserving $package $candidate for $file_arch"
    (
        cd "$DEBS_DIR"
        apt-get "${apt_options[@]}" download "$query=$candidate"
    )
done
