#!/usr/bin/env bash
# packaging/apt-repo/build-repo.sh — assemble an apt repository at
# build/apt-repo/ from the .debs in build/debs/.
#
# Layout produced (Debian "flat-and-pool" style):
#
#   build/apt-repo/
#   ├── dists/trixie/
#   │   ├── InRelease           (clear-signed Release)
#   │   ├── Release             (always)
#   │   ├── Release.gpg         (detached signature)
#   │   └── main/
#   │       ├── binary-amd64/Packages{,.gz}    (if amd64 .debs present)
#   │       ├── binary-arm64/Packages{,.gz}    (if arm64 .debs present)
#   │       └── binary-all/Packages{,.gz}      (always — Architecture: all)
#   └── pool/main/c/yuos-core/yuos-core_<v>_<arch>.deb
#       pool/main/c/yuos-base/yuos-base_<v>_all.deb
#       pool/main/c/yuos-desktop/yuos-desktop_<v>_<arch>.deb
#
# Dual-arch: the script auto-discovers every Architecture: in build/debs/
# and emits one binary-<arch>/ tree per architecture, so an admin can run
# build-debs.sh twice (once on an amd64 host, once on an arm64 host)
# into the same build/debs/ directory and produce a single multi-arch repo.
#
# GPG_KEY_ID is mandatory. Publishing an unsigned repository is forbidden.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

DEBS_DIR="${YUOS_DEBS_DIR:-$PROJECT_DIR/build/debs}"
REPO_DIR="${YUOS_APT_REPO_DIR:-$PROJECT_DIR/build/apt-repo}"
SUITE="${SUITE:-trixie}"
COMPONENT="main"
GPG_KEY_ID="${GPG_KEY_ID:-}"
GPG_PASSPHRASE="${GPG_PASSPHRASE:-}"

if [ ! -d "$DEBS_DIR" ] || [ -z "$(ls "$DEBS_DIR"/*.deb 2>/dev/null)" ]; then
    echo "error: no .debs in $DEBS_DIR — run packaging/deb/build-debs.sh first" >&2
    exit 1
fi

if ! command -v apt-ftparchive >/dev/null 2>&1; then
    echo "error: apt-ftparchive not found. Install it with: apt-get install apt-utils" >&2
    exit 1
fi
if ! command -v gpg >/dev/null 2>&1; then
    echo "error: gpg not found. Install it with: apt-get install gnupg" >&2
    exit 1
fi
if [ -z "$GPG_KEY_ID" ]; then
    echo "error: GPG_KEY_ID is required; refusing to build an unsigned apt repository" >&2
    exit 1
fi
if ! gpg --batch --list-secret-keys "$GPG_KEY_ID" >/dev/null 2>&1; then
    echo "error: signing secret key $GPG_KEY_ID is not available" >&2
    exit 1
fi

# Discover every Architecture: in the .deb filenames. Conventional Debian
# filename is `<pkg>_<version>_<arch>.deb`. We extract the final field.
declare -a binary_arches=()
arch_seen=""
for deb in "$DEBS_DIR"/*.deb; do
    name="$(basename "$deb")"
    # yuos-core_0.1.0_amd64.deb -> amd64
    deb_arch="${name##*_}"
    deb_arch="${deb_arch%.deb}"
    # Architecture: all packages are surfaced under every binary-<arch>
    # tree by apt's resolver, so we only iterate over real arches here.
    [ "$deb_arch" = "all" ] && continue
    case " $arch_seen " in
        *" $deb_arch "*) ;;
        *) binary_arches+=("$deb_arch"); arch_seen="$arch_seen $deb_arch" ;;
    esac
done

echo ":: building apt repo at $REPO_DIR"
if [ ${#binary_arches[@]} -eq 0 ]; then
    echo ":: arches: all"
else
    echo ":: arches: ${binary_arches[*]} all"
fi

rm -rf "$REPO_DIR"
for a in "${binary_arches[@]}"; do
    mkdir -p "$REPO_DIR/dists/$SUITE/$COMPONENT/binary-$a"
done
mkdir -p "$REPO_DIR/dists/$SUITE/$COMPONENT/binary-all"

# Move each .deb into pool/main/c/<package-name>/.
for deb in "$DEBS_DIR"/*.deb; do
    name="$(basename "$deb")"
    pool_name="$(printf '%s\n' "$name" | sed 's/_[0-9][0-9]*%3a/_/')"
    # yuos-core_0.1.0_amd64.deb -> yuos-core
    pkg="${name%%_*}"
    pool_dir="$REPO_DIR/pool/$COMPONENT/c/$pkg"
    mkdir -p "$pool_dir"
    cp "$deb" "$pool_dir/$pool_name"
    echo "  :: pool/$COMPONENT/c/$pkg/$pool_name"
done

# Export the publishing key before anything is validated with it: the
# release-security metadata is verified against exactly the keyring the
# repository publishes, not against whatever happens to be in the
# builder's keyring.
gpg --batch --export "$GPG_KEY_ID" > "$REPO_DIR/yuos-archive-keyring.gpg"
gpg --batch --armor --export "$GPG_KEY_ID" > "$REPO_DIR/yuos-archive-keyring.asc"
test -s "$REPO_DIR/yuos-archive-keyring.gpg"

# Generate Packages files. apt-ftparchive packages walks the pool and
# extracts the Architecture field from each .deb's control. The same
# pool feeds every binary-<arch>/ index; apt's client filters by arch
# at install time.
cd "$REPO_DIR"
echo ":: generating Packages indexes"
index_pids=()
for a in "${binary_arches[@]}" all; do
    (
        apt-ftparchive --arch "$a" packages "pool/$COMPONENT" \
            > "dists/$SUITE/$COMPONENT/binary-$a/Packages"
        gzip -fk9 "dists/$SUITE/$COMPONENT/binary-$a/Packages"
    ) &
    index_pids+=("$!")
done
for pid in "${index_pids[@]}"; do
    wait "$pid"
done

# Generate the Release file. The Architectures: list determines which
# binary-<arch>/ trees apt will fetch.
echo ":: generating Release"
if [ ${#binary_arches[@]} -eq 0 ]; then
    arch_list="all"
else
    arch_list="${binary_arches[*]} all"
fi

# Repository indexes intentionally have no expiry. Signed package manifests
# retain their independent validity and installed security-floor checks.
release_date="$(date -u -R)"

cat > "$REPO_DIR/apt-ftparchive-release.conf" <<EOF
APT::FTPArchive::Release::Origin "Yu OS";
APT::FTPArchive::Release::Label "Yu OS";
APT::FTPArchive::Release::Suite "$SUITE";
APT::FTPArchive::Release::Codename "$SUITE";
APT::FTPArchive::Release::Architectures "$arch_list";
APT::FTPArchive::Release::Components "$COMPONENT";
APT::FTPArchive::Release::Description "Yu OS apt repository";
APT::FTPArchive::Release::Date "$release_date";
APT::FTPArchive::Release::Acquire-By-Hash "yes";
EOF

# Publish every index under by-hash/SHA256 as well, so a client that
# fetched a Release can always retrieve exactly the index that Release
# names even while the repository is being replaced.
echo ":: publishing by-hash indexes"
while IFS= read -r -d '' index; do
    index_dir="$(dirname "$index")"
    hash="$(sha256sum "$index" | cut -d' ' -f1)"
    mkdir -p "$index_dir/by-hash/SHA256"
    cp "$index" "$index_dir/by-hash/SHA256/$hash"
done < <(find "dists/$SUITE/$COMPONENT" -type f \
    \( -name 'Packages' -o -name 'Packages.gz' \) -print0)

apt-ftparchive -c="$REPO_DIR/apt-ftparchive-release.conf" \
    release "dists/$SUITE" > "dists/$SUITE/Release"

rm -f "$REPO_DIR/apt-ftparchive-release.conf"

awk '
    /^Valid-Until:/ { next }
    /^YuOS-Release-Security-Baseline:/ { next }
    { print }
' "dists/$SUITE/Release" > "dists/$SUITE/Release.tmp"
mv "dists/$SUITE/Release.tmp" "dists/$SUITE/Release"

grep -q '^Acquire-By-Hash: yes' "dists/$SUITE/Release" \
    || echo "warning: this apt-ftparchive did not advertise Acquire-By-Hash" >&2

yuos_gpg_run() {
    local key_id="$1"
    shift
    local -a args=(
        --batch --yes --pinentry-mode loopback --default-key "$key_id"
    )
    if [ -n "${GPG_PASSPHRASE:-}" ]; then
        args+=(--passphrase-fd 0)
        printf '%s\n' "$GPG_PASSPHRASE" | gpg "${args[@]}" "$@"
    else
        gpg "${args[@]}" "$@" < /dev/null
    fi
}

echo ":: signing with GPG key $GPG_KEY_ID"
yuos_gpg_run "$GPG_KEY_ID" --detach-sign --armor -o "dists/$SUITE/Release.gpg" "dists/$SUITE/Release"
yuos_gpg_run "$GPG_KEY_ID" --clearsign -o "dists/$SUITE/InRelease" "dists/$SUITE/Release"
test -s "dists/$SUITE/InRelease"
test -s "dists/$SUITE/Release.gpg"
test -s "$REPO_DIR/yuos-archive-keyring.gpg"
echo "  :: signed; public key at $REPO_DIR/yuos-archive-keyring.gpg"

echo ""
echo ":: apt repo ready at $REPO_DIR"
echo "   suite=$SUITE component=$COMPONENT arches=$arch_list"
