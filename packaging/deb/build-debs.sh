#!/usr/bin/env bash
# packaging/deb/build-debs.sh -- assemble yuos-core and yuos-base
# from already-built binaries and source-tree files.
#
# Output: $PROJECT_DIR/build/debs/
#
# Usage:
#   ./packaging/deb/build-debs.sh [all|core|base]
#
# Required tools: dpkg-deb, fakeroot (or run as root).
# Optional:       gzip, find, install, sed.
#
# Inputs:
#   target/<RUST_TARGET>/release/yu          (built by cargo for $ARCH)
#   build/app-packages/                       (authenticated independent App APT inputs)
#   skills/                                               (source tree)
#   rootfs/overlay/etc/yuos/*, rootfs/overlay/usr/...      (source tree)
#   rootfs/features/systemd/overlay/usr/lib/systemd/...   (source tree)
#
# Architecture: $ARCH (default = host). Switches both the Rust target
# triple searched for binaries and the `Architecture:` field in the
# emitted .deb. Native-only — see scripts/lib/arch.sh.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

source "$PROJECT_DIR/scripts/lib/arch.sh"

OUT_DIR="${YUOS_DEB_OUT_DIR:-$PROJECT_DIR/build/debs}"
STAGE_DIR="${YUOS_DEB_STAGE_DIR:-$PROJECT_DIR/build/deb-staging}"

source "$PROJECT_DIR/scripts/lib/package-version.sh"
VERSION="$(package_version "$PROJECT_DIR")"
PACKAGE_SET="${1:-all}"
if [ "$#" -gt 1 ]; then
    echo "usage: $0 [all|core|base]" >&2
    exit 2
fi
case "$PACKAGE_SET" in
    all|core|base) ;;
    *)
        echo "error: unknown package set '$PACKAGE_SET'; expected all, core, or base" >&2
        exit 2
        ;;
esac

DPKG_DEB="$(command -v dpkg-deb || true)"
if [ -z "$DPKG_DEB" ]; then
    echo "error: dpkg-deb not found. Install it with: apt-get install dpkg-dev" >&2
    exit 1
fi
DPKG_DEB_THREADS=()
if "$DPKG_DEB" --help 2>/dev/null | grep -q -- '--threads-max'; then
    DPKG_DEB_THREADS=(--threads-max=0)
fi
RELEASE_SECURITY_DIR="$PROJECT_DIR/packaging/release-security"
source "$RELEASE_SECURITY_DIR/sign-manifest.sh"
# Reject an unusable requested key before fetching App inputs or changing staging.
RELEASE_SECURITY_PASSPHRASE="${GPG_PASSPHRASE:-}"
unset GPG_PASSPHRASE
RELEASE_SECURITY_KEY_ID="$(yuos_resolve_signing_key)" || exit 1

if [ "$PACKAGE_SET" = all ] || [ "$PACKAGE_SET" = core ]; then
    python3 "$PROJECT_DIR/scripts/app_packages.py" check-version --version "$VERSION"
    if ! python3 "$PROJECT_DIR/scripts/app_packages.py" check \
        --variant agent --architecture "$DEB_ARCH" >/dev/null 2>&1; then
        echo "  :: official App packages (agent/$DEB_ARCH) not prepared -- fetching them"
        python3 "$PROJECT_DIR/scripts/app_packages.py" prepare \
            --variant agent --architecture "$DEB_ARCH" >/dev/null
    fi
fi

# Prefer fakeroot so files in the .deb are owned by root even when this
# script is invoked unprivileged. Fall back to running directly when
# already root or fakeroot is missing.
if [ "$(id -u)" -eq 0 ]; then
    FAKEROOT=""
elif command -v fakeroot >/dev/null 2>&1; then
    FAKEROOT="fakeroot --"
else
    echo "warning: not root and fakeroot not available — files in .debs will" >&2
    echo "         be owned by uid=$(id -u). Install 'fakeroot' to fix." >&2
    FAKEROOT=""
fi

# The security epoch travels as the Debian epoch, so APT orders an
# emergency release above everything published before it. Debian
# encodes the epoch colon as %3a in artifact file names.
FILE_VERSION="${VERSION//:/%3a}"

echo ":: yuos deb build — version $VERSION arch $DEB_ARCH"

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR" "$OUT_DIR"
# The package contract has exactly three names. Never let obsolete local
# artifacts leak into a newly generated repository.
find "$OUT_DIR" -maxdepth 1 -type f -name 'yuos-*.deb' \
    ! -name 'yuos-core_*.deb' \
    ! -name 'yuos-base_*.deb' \
    ! -name 'yuos-desktop_*.deb' \
    -delete
case "$PACKAGE_SET" in
    all)
        rm -f "$OUT_DIR"/yuos-core_*_"$DEB_ARCH".deb
        rm -f "$OUT_DIR"/yuos-base_*_all.deb
        ;;
    core) rm -f "$OUT_DIR"/yuos-core_*_"$DEB_ARCH".deb ;;
    base) rm -f "$OUT_DIR"/yuos-base_*_all.deb ;;
esac

###############################################################################
# Helper: verify and locate a built binary across known target dirs.
#
# Order: prefer the $ARCH-specific Rust target (musl, then gnu, then plain
# release/), then unsuffixed release/ as a final fallback (when cargo was
# invoked without --target on a native build). Every candidate is checked
# against the target Debian architecture before it can enter a package.
###############################################################################
binary_matches_arch() {
    local path="$1" expected_machine machine magic
    magic="$(od -An -tx1 -N4 "$path" 2>/dev/null | tr -d ' \n')"
    if [ "$magic" != "7f454c46" ]; then
        echo "  :: ignoring non-ELF binary candidate: $path" >&2
        return 1
    fi
    machine="$(od -An -tx1 -j18 -N2 "$path" 2>/dev/null | tr -d ' \n')"
    case "$DEB_ARCH" in
        amd64) expected_machine=3e00 ;;
        arm64) expected_machine=b700 ;;
        *)
            echo "error: no ELF machine mapping for Debian arch $DEB_ARCH" >&2
            return 1
            ;;
    esac
    if [ "$machine" != "$expected_machine" ]; then
        echo "  :: ignoring wrong-architecture binary ($machine != $expected_machine): $path" >&2
        return 1
    fi
    return 0
}

find_bin() {
    local name="$1"
    local preferred_target="${2:-}"
    local gnu_target="${RUST_TARGET/-musl/-gnu}"
    local candidate
    for candidate in \
        ${preferred_target:+"$PROJECT_DIR/target/$preferred_target/release/$name"} \
        "$PROJECT_DIR/target/$RUST_TARGET/release/$name" \
        "$PROJECT_DIR/target/$gnu_target/release/$name" \
        "$PROJECT_DIR/target/release/$name" \
        "$PROJECT_DIR/core/target/$RUST_TARGET/release/$name" \
        "$PROJECT_DIR/core/target/release/$name" \
        "$PROJECT_DIR/desktop/agent/target/$RUST_TARGET/release/$name" \
        "$PROJECT_DIR/desktop/agent/target/release/$name"; do
        if [ -f "$candidate" ] && binary_matches_arch "$candidate"; then
            echo "$candidate"
            return 0
        fi
    done
    return 1
}

###############################################################################
# Helper: make sure `cargo` is on PATH.
#
# This script normally runs as part of `sudo ./build.sh`, so $HOME is /root
# and a rustup toolchain installed under the invoking user's home is not on
# PATH. Probe the usual locations (including the sudo-invoking user's home)
# before giving up.
###############################################################################
ensure_cargo() {
    # Resolve the sudo-invoking user's home up front. Under `sudo ./build.sh`,
    # $HOME is /root but the Rust toolchain is usually installed in the
    # invoking user's home (~/.rustup, ~/.cargo). cargo there is a rustup proxy
    # that, when run as root, would look at /root/.rustup (empty) and fail with
    # "rustup could not choose a version of cargo to run". Point RUSTUP_HOME at
    # the user's toolchain so the existing install is reused (no second,
    # root-owned toolchain). Leave CARGO_HOME at root's default so build caches
    # are not written into the user's home as root.
    local sudo_home=""
    if [ -n "${SUDO_USER:-}" ]; then
        sudo_home="$(getent passwd "$SUDO_USER" 2>/dev/null | cut -d: -f6)"
    fi
    if [ -n "$sudo_home" ] && [ -z "${RUSTUP_HOME:-}" ] && [ -d "$sudo_home/.rustup" ]; then
        export RUSTUP_HOME="$sudo_home/.rustup"
    fi

    # 1. Make sure a `cargo` is on PATH.
    if ! command -v cargo >/dev/null 2>&1; then
        local dir
        for dir in \
            "$HOME/.cargo/bin" \
            "/root/.cargo/bin" \
            "${sudo_home:+$sudo_home/.cargo/bin}"; do
            [ -n "$dir" ] && [ -x "$dir/cargo" ] && { export PATH="$dir:$PATH"; break; }
        done
    fi
    if ! command -v cargo >/dev/null 2>&1; then
        echo "error: cargo not found — the Rust toolchain is required to build the" >&2
        echo "       yu / yuosd binaries. Install it with:" >&2
        echo "         curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y" >&2
        echo "         . \"\$HOME/.cargo/env\"" >&2
        echo "       (when building under sudo, the toolchain is still found via" >&2
        echo "       \$SUDO_USER's home, so a normal user-level rustup install is fine)." >&2
        exit 1
    fi
    # 2. Make sure cargo can actually run. When `cargo` is a rustup proxy with
    #    no default toolchain (e.g. installed via `apt install rustup`), it
    #    errors out: "rustup could not choose a version of cargo to run".
    #    Self-heal by installing and selecting the stable toolchain. rustup may
    #    live next to cargo (same dir) even when not on PATH, so look there too.
    if ! cargo --version >/dev/null 2>&1; then
        local rustup_bin
        rustup_bin="$(command -v rustup 2>/dev/null || true)"
        if [ -z "$rustup_bin" ]; then
            local cargo_dir
            cargo_dir="$(dirname "$(command -v cargo)")"
            [ -x "$cargo_dir/rustup" ] && rustup_bin="$cargo_dir/rustup"
        fi
        if [ -n "$rustup_bin" ]; then
            echo "  :: no default Rust toolchain configured — installing stable" >&2
            "$rustup_bin" toolchain install stable >&2 || true
            "$rustup_bin" default stable >&2 || true
        fi
    fi
    if ! cargo --version >/dev/null 2>&1; then
        echo "error: cargo is present but cannot run. If it is a rustup proxy with" >&2
        echo "       no default toolchain, set one with:  rustup default stable" >&2
        exit 1
    fi
    if [ "$(id -u)" -eq 0 ] && command -v apt-get >/dev/null 2>&1; then
        local host_pkgs=(
            build-essential pkg-config musl-tools dpkg-dev fakeroot
            libasound2-dev libxkbcommon-dev libwayland-dev
        )
        local missing_pkgs=() pkg
        for pkg in "${host_pkgs[@]}"; do
            if [ "$(dpkg-query -W -f='${db:Status-Status}' "$pkg" 2>/dev/null || true)" != "installed" ]; then
                missing_pkgs+=("$pkg")
            fi
        done
        if [ "${#missing_pkgs[@]}" -gt 0 ]; then
            echo "  :: installing missing host build packages: ${missing_pkgs[*]}" >&2
            DEBIAN_FRONTEND=noninteractive apt-get update -qq >&2
            DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${missing_pkgs[@]}" >&2
        fi
    fi
    return 0
}

ensure_rust_target() {
    local target="$1"
    ensure_cargo
    local rustup_bin
    rustup_bin="$(command -v rustup 2>/dev/null || true)"
    if [ -z "$rustup_bin" ]; then
        local cargo_dir
        cargo_dir="$(dirname "$(command -v cargo)")"
        [ -x "$cargo_dir/rustup" ] && rustup_bin="$cargo_dir/rustup"
    fi
    if [ -n "$rustup_bin" ] \
        && ! "$rustup_bin" target list --installed 2>/dev/null | grep -qx "$target"; then
        echo "  :: rust target $target not installed — adding" >&2
        if [ "$(id -u)" -eq 0 ] && [ -n "${SUDO_USER:-}" ] && command -v runuser >/dev/null 2>&1; then
            runuser -u "$SUDO_USER" -- "$rustup_bin" target add "$target" >&2 || "$rustup_bin" target add "$target" >&2 || true
        else
            "$rustup_bin" target add "$target" >&2 || true
        fi
    fi
}

###############################################################################
# Helper: locate a built binary, compiling its crate on demand if missing.
#
# build-debs.sh assembles already-built binaries; CI compiles them as
# separate cached steps before calling the rootfs build. A local
# `./build.sh` has no such step, so compile on demand here the first time a
# required binary is absent. The build always names an explicit target, so a
# cross-enabled packaging run cannot silently produce a host-architecture
# binary. No-op in CI (binaries already present, so find_bin succeeds and
# cargo never runs).
#
# The target defaults to $RUST_TARGET (musl, static). Callers override it for
# crates that cannot link against musl.
#
#   $1 = binary name to locate   $2 = cargo package to build if missing
#   $3 = target triple (optional, default $RUST_TARGET)
###############################################################################
BUILT_TARGETS_FILE="$STAGE_DIR/.built-targets"
: > "$BUILT_TARGETS_FILE"

target_already_built() {
    grep -Fxq "$1" "$BUILT_TARGETS_FILE" 2>/dev/null
}

mark_target_built() {
    printf '%s\n' "$1" >> "$BUILT_TARGETS_FILE"
}

ensure_bin() {
    local bin="$1" pkg="$2" target="${3:-$RUST_TARGET}" path key
    key="pkg:$target:$pkg"
    if [ "${YUOS_USE_PREBUILT_BINS:-0}" = 1 ] && path="$(find_bin "$bin" "$target")"; then
        echo "$path"
        return 0
    fi
    if ! target_already_built "$key"; then
        ensure_rust_target "$target"
        echo "  :: building $pkg (cargo build --release --target $target -p $pkg)" >&2
        ( cd "$PROJECT_DIR" && cargo build --release --target "$target" -p "$pkg" ) >&2
        mark_target_built "$key"
    fi
    find_bin "$bin" "$target"
}

ensure_launcher_backend() {
    local path target="${RUST_TARGET/-musl/-gnu}" key
    key="launcher-backend:$target"
    if [ "${YUOS_USE_PREBUILT_BINS:-0}" = 1 ] && path="$(find_bin pop-launcher-bin "$target")"; then
        echo "$path"
        return 0
    fi
    if ! target_already_built "$key"; then
        ensure_rust_target "$target"
        ( cd "$PROJECT_DIR" && cargo build --release --locked --target "$target" \
            --target-dir "$PROJECT_DIR/target" \
            --manifest-path desktop/launcher-backend/Cargo.toml -p pop-launcher-bin ) >&2
        mark_target_built "$key"
    fi
    find_bin pop-launcher-bin "$target"
}

ensure_nearby_bin() {
    local bin="$1" path target="${RUST_TARGET/-musl/-gnu}" key
    key="nearby:$target"
    if [ "${YUOS_USE_PREBUILT_BINS:-0}" = 1 ] && path="$(find_bin "$bin" "$target")"; then
        echo "$path"
        return 0
    fi
    if ! target_already_built "$key"; then
        ensure_rust_target "$target"
        ( cd "$PROJECT_DIR" && cargo build --release --locked --target "$target" \
            --target-dir "$PROJECT_DIR/target" \
            --manifest-path crates/yuos-nearby/Cargo.toml --bins ) >&2
        mark_target_built "$key"
    fi
    find_bin "$bin" "$target"
}

# The graphical Agent links the target's glibc and display libraries.
ensure_agent_gui_bin() {
    local bin="$1" path target="${RUST_TARGET/-musl/-gnu}" key
    if [ "${YUOS_USE_PREBUILT_BINS:-0}" = 1 ] && path="$(find_bin "$bin" "$target")"; then
        echo "$path"
        return 0
    fi
    if [ "$bin" = yuos-ask-launcher ]; then
        key="ask-launcher:$target"
        if ! target_already_built "$key"; then
            ensure_rust_target "$target"
            ( cd "$PROJECT_DIR" && cargo build --release --locked --target "$target" \
                --target-dir "$PROJECT_DIR/target" \
                --manifest-path yuos-sdk/rust/Cargo.toml --bin yuos-ask-launcher ) >&2
            mark_target_built "$key"
        fi
    else
        key="agent-gui:$target"
        if ! target_already_built "$key"; then
            ensure_rust_target "$target"
            ( cd "$PROJECT_DIR" && cargo build --release --locked --target "$target" \
                --target-dir "$PROJECT_DIR/target" \
                --manifest-path desktop/agent/Cargo.toml --workspace ) >&2
            mark_target_built "$key"
        fi
    fi
    find_bin "$bin" "$target"
}

###############################################################################
# Helper: render control file with __VERSION__ and __ARCH__ substituted.
###############################################################################
render_control() {
    local src="$1"
    local dst="$2"
    sed -e "s/__VERSION__/$VERSION/g" \
        -e "s/__ARCH__/$DEB_ARCH/g" \
        -e "s/__ABI__/$SECURITY_ABI/g" \
        -e "s/__SECURITY_EPOCH__/$SECURITY_EPOCH/g" \
        -e "s/__MIN_CORE__/$MIN_CORE_VERSION/g" \
        -e "s/__MIN_BASE__/$MIN_BASE_VERSION/g" \
        -e "s/__MIN_DESKTOP__/$MIN_DESKTOP_VERSION/g" \
        -e "s/__NATIVE_AGENT_DEPS__/${NATIVE_AGENT_DEPS:-}/g" \
        "$src" > "$dst"
}

###############################################################################
# Release-security metadata.
#
# APT signatures answer "did the publisher produce these bytes?". They
# cannot answer "is this the current release?" — an old artifact stays
# validly signed forever. Every package therefore carries a canonical,
# signed release manifest binding its security epoch, version, component
# digests and compatibility window, and a preinst that refuses to unpack
# a release this machine has already moved past.
#
# See packaging/release-security/ and docs/updating.md.
###############################################################################
RELEASE_SECURITY_POLICY="$RELEASE_SECURITY_DIR/policy.json"
MAKE_MANIFEST="$RELEASE_SECURITY_DIR/make-manifest.py"

if ! command -v python3 >/dev/null 2>&1; then
    echo "error: python3 is required to generate release-security metadata" >&2
    exit 1
fi
read -r SECURITY_EPOCH SECURITY_ABI MIN_CORE_VERSION MIN_BASE_VERSION MIN_DESKTOP_VERSION < <(
    python3 - "$RELEASE_SECURITY_POLICY" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
mc = doc["minimum_compatible"]
print(doc["security_epoch"], doc["abi"], mc["yuos-core"], mc["yuos-base"], mc["yuos-desktop"])
PY
)
RELEASE_SECURITY_SUITE="${SUITE:-trixie}"
# Reproducible timestamps: two builds of the same commit must produce
# byte-identical manifests, so the embedded digests are stable.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
    SOURCE_DATE_EPOCH="$(git_readonly -C "$PROJECT_DIR" log -1 --pretty=%ct 2>/dev/null || true)"
    [ -n "$SOURCE_DATE_EPOCH" ] && export SOURCE_DATE_EPOCH
fi

# Emit <stage>/usr/lib/yuos/release-security/<package>/manifest.json{,.asc}.
#
# Every package writes into its **own** subdirectory. Two packages must
# never own the same regular file: dpkg would let whichever unpacked
# last decide what the others' maintainer scripts read.
write_release_manifest() {
    local package="$1" stage="$2" arch="$3"
    install -d -m 0755 "$stage/usr/lib/yuos/release-security"
    yuos_write_release_manifest \
        "$RELEASE_SECURITY_KEY_ID" "$RELEASE_SECURITY_PASSPHRASE" \
        "$MAKE_MANIFEST" "$package" "$VERSION" "$arch" \
        "$RELEASE_SECURITY_SUITE" "$stage" "$RELEASE_SECURITY_POLICY" \
        "$stage/usr/lib/yuos/release-security/$package/manifest.json" || exit 1
}

# Render the shared preinst with this package's identity and its signed
# release manifest embedded verbatim: a preinst runs before any of its
# own package's files exist, so the candidate has to carry its evidence.
render_security_preinst() {
    local package="$1" stage="$2"
    "$RELEASE_SECURITY_DIR/render-preinst.sh" \
        "$package" "$VERSION" "$SECURITY_EPOCH" "$stage" "$stage/DEBIAN/preinst"
}


SYSTEM_UNITS_SRC="$PROJECT_DIR/rootfs/features/systemd/overlay/usr/lib/systemd/system"

###############################################################################
# 1. yuos-core (unified Yu OS core system services, App host and Yu Agent)
###############################################################################
if [ "$PACKAGE_SET" = "all" ] || [ "$PACKAGE_SET" = "core" ]; then
echo "===> staging yuos-core"
CORE_STAGE="$STAGE_DIR/yuos-core"
mkdir -p \
    "$CORE_STAGE/DEBIAN" \
    "$CORE_STAGE/etc/apt/apt.conf.d" \
    "$CORE_STAGE/etc/yuos" \
    "$CORE_STAGE/etc/yuos/trust/publishers.d" \
    "$CORE_STAGE/usr/lib/yuos/apt" \
    "$CORE_STAGE/usr/lib/yuos/bin" \
    "$CORE_STAGE/usr/lib/yuos/python" \
    "$CORE_STAGE/usr/lib/yuos/release-security" \
    "$CORE_STAGE/usr/lib/yuos/skills" \
    "$CORE_STAGE/usr/lib/yuos/trust/publishers.d" \
    "$CORE_STAGE/usr/lib/systemd/system" \
    "$CORE_STAGE/usr/lib/systemd/user" \
    "$CORE_STAGE/usr/local/bin" \
    "$CORE_STAGE/usr/share/polkit-1/actions"
chmod 0755 "$CORE_STAGE/DEBIAN"

# Extension-provenance trust roots.
#
#   /usr/lib/yuos/trust/publishers.d — vendor keys shipped by this package
#   /etc/yuos/trust/publishers.d     — operator-managed keys (never shipped)
#
# Both must be root-owned and free of group/world write bits; the loader
# refuses a root that fails those checks and reports it as a diagnostic
# rather than silently widening trust. Ownership is asserted by dpkg
# (packages install as root); the modes are set explicitly here.
chmod 0755 \
    "$CORE_STAGE/usr/lib/yuos/trust" \
    "$CORE_STAGE/usr/lib/yuos/trust/publishers.d" \
    "$CORE_STAGE/etc/yuos/trust" \
    "$CORE_STAGE/etc/yuos/trust/publishers.d"
VENDOR_TRUST_SRC="$SCRIPT_DIR/yuos-core/trust/publishers.d"
if [ -d "$VENDOR_TRUST_SRC" ]; then
    for trust_file in "$VENDOR_TRUST_SRC"/*.json; do
        [ -e "$trust_file" ] || continue
        # Refuse to ship anything that looks like private key material.
        if grep -q '"private_key"' "$trust_file"; then
            echo "error: vendor trust file carries private key material: $trust_file" >&2
            exit 1
        fi
        install -m 0644 "$trust_file" \
            "$CORE_STAGE/usr/lib/yuos/trust/publishers.d/$(basename "$trust_file")"
    done
fi

install -m 644 "$SCRIPT_DIR/yuos-core/conffiles" "$CORE_STAGE/DEBIAN/conffiles"
install -Dm0644 "$PROJECT_DIR/packaging/apt-repo/yuos-archive-keyring.gpg" \
    "$CORE_STAGE/usr/share/keyrings/yuos-archive-keyring.gpg"
install -Dm0644 "$SCRIPT_DIR/yuos-core/yuos.sources" \
    "$CORE_STAGE/etc/apt/sources.list.d/yuos.sources"
install -Dm0644 "$PROJECT_DIR/core/assets/app-store-archive-key.asc" \
    "$CORE_STAGE/usr/share/keyrings/yuos-apps-archive-key.asc"
install -Dm0644 "$SCRIPT_DIR/yuos-core/yuos-apps.sources" \
    "$CORE_STAGE/etc/apt/sources.list.d/yuos-apps.sources"
install -Dm0644 "$SCRIPT_DIR/yuos-core/helium-archive-key.asc" \
    "$CORE_STAGE/usr/share/keyrings/yuos-helium-archive-key.asc"
install -Dm0644 "$SCRIPT_DIR/yuos-core/yuos-helium.sources" \
    "$CORE_STAGE/etc/apt/sources.list.d/yuos-helium.sources"
install -Dm0644 "$SCRIPT_DIR/yuos-core/yuos-helium.pref" \
    "$CORE_STAGE/etc/apt/preferences.d/yuos-helium.pref"
render_control "$SCRIPT_DIR/yuos-core/postinst" "$CORE_STAGE/DEBIAN/postinst.body"
{
    cat "$SCRIPT_DIR/yuos-core/extension-identities.sh"
    tail -n +2 "$CORE_STAGE/DEBIAN/postinst.body"
} > "$CORE_STAGE/DEBIAN/postinst"
rm -f "$CORE_STAGE/DEBIAN/postinst.body"
chmod 0755 "$CORE_STAGE/DEBIAN/postinst"
install -m 755 "$SCRIPT_DIR/yuos-core/prerm" "$CORE_STAGE/DEBIAN/prerm"
{
    cat "$SCRIPT_DIR/yuos-core/extension-identities.sh"
    tail -n +2 "$SCRIPT_DIR/yuos-core/postrm"
} > "$CORE_STAGE/DEBIAN/postrm"
chmod 0755 "$CORE_STAGE/DEBIAN/postrm"
install -d -m 755 "$CORE_STAGE/usr/lib/sysusers.d"
install -d -m 755 "$CORE_STAGE/usr/lib/yuos/extensions"
install -m 644 "$SCRIPT_DIR/yuos-core/yuos-agent.sysusers" \
    "$CORE_STAGE/usr/lib/sysusers.d/yuos-agent.conf"

YUOS_BIN="$(ensure_bin yu yu)" || { echo "error: yu binary not built" >&2; exit 1; }
YUOSD_BIN="$(ensure_bin yuosd yu)" || { echo "error: yuosd binary not built" >&2; exit 1; }
AGENTD_BIN="$(ensure_bin yuos-agentd yu)" || {
    echo "error: yuos-agentd binary not built" >&2; exit 1; }
EXTENSION_HOST_BIN="$(ensure_bin yuos-extension-host yu)" || {
    echo "error: yuos-extension-host binary not built" >&2; exit 1; }
NEARBY_WORKER_BIN="$(ensure_nearby_bin yuos-nearby-worker)" || {
    echo "error: yuos-nearby-worker binary not built" >&2; exit 1; }
NEARBY_RADIO_BIN="$(ensure_nearby_bin yuos-nearby-radio)" || {
    echo "error: yuos-nearby-radio binary not built" >&2; exit 1; }
APPROVAL_HELPER_BIN="$(ensure_bin yuos-approval-helper yu)" || {
    echo "error: yuos-approval-helper binary not built" >&2; exit 1; }
APP_RUNNER_BIN="$(ensure_bin yuos-app-runner yu)" || {
    echo "error: yuos-app-runner binary not built" >&2; exit 1; }
GUI_RUNNER_BIN="$(ensure_bin yuos-gui-runner yu)" || {
    echo "error: yuos-gui-runner binary not built" >&2; exit 1; }
NOTIFICATION_PANEL_BIN="$(ensure_bin yuos-notification-panel yu)" || {
    echo "error: yuos-notification-panel binary not built" >&2; exit 1; }
LAUNCHER_BACKEND_BIN="$(ensure_launcher_backend)" || {
    echo "error: OS Launcher backend binary not built" >&2; exit 1; }
APP_APT_HOOK_BIN="$(ensure_bin yuos-app-apt-hook yu)" || {
    echo "error: yuos-app-apt-hook binary not built" >&2; exit 1; }
# The update downgrade-protection verifier. Maintainer scripts, the APT
# pre-install hook and operators all call this one binary instead of
# re-deriving Debian version ordering in shell.
SECURITY_FLOOR_BIN="$(ensure_bin yuos-security-floor yu)" || {
    echo "error: yuos-security-floor binary not built" >&2; exit 1; }

echo "  :: yu                     <- $YUOS_BIN"
echo "  :: yuosd                  <- $YUOSD_BIN"
echo "  :: yuos-agentd            <- $AGENTD_BIN"
echo "  :: yuos-extension-host    <- $EXTENSION_HOST_BIN"
echo "  :: yuos-approval-helper   <- $APPROVAL_HELPER_BIN (also yuos-admin-approval-helper)"
echo "  :: yuos-app-runner        <- $APP_RUNNER_BIN"
echo "  :: yuos-gui-runner        <- $GUI_RUNNER_BIN"
echo "  :: yuos-notification-panel <- $NOTIFICATION_PANEL_BIN"
echo "  :: yuos-app-apt-hook      <- $APP_APT_HOOK_BIN"
echo "  :: yuos-security-floor    <- $SECURITY_FLOOR_BIN"
install -m 755 "$YUOS_BIN" "$CORE_STAGE/usr/local/bin/yu"
install -m 755 "$YUOSD_BIN" "$CORE_STAGE/usr/local/bin/yuosd"
install -m 755 "$AGENTD_BIN" "$CORE_STAGE/usr/local/bin/yuos-agentd"
install -m 755 "$EXTENSION_HOST_BIN" "$CORE_STAGE/usr/local/bin/yuos-extension-host"
install -Dm0755 "$NEARBY_WORKER_BIN" "$CORE_STAGE/usr/lib/yuos/bin/yuos-nearby-worker"
install -Dm0755 "$NEARBY_RADIO_BIN" "$CORE_STAGE/usr/lib/yuos/bin/yuos-nearby-radio"
install -Dm0644 "$PROJECT_DIR/crates/yuos-nearby/OWLY-LICENSE" \
    "$CORE_STAGE/usr/share/doc/yuos-core/nearby-owly.LICENSE"
install -Dm0644 "$PROJECT_DIR/crates/yuos-nearby/PROVENANCE.md" \
    "$CORE_STAGE/usr/share/doc/yuos-core/nearby-PROVENANCE.md"
install -Dm0644 "$PROJECT_DIR/crates/yuos-nearby/vendor/owlyd/PROVENANCE.md" \
    "$CORE_STAGE/usr/share/doc/yuos-core/vendor/owlyd/PROVENANCE.md"
install -Dm0644 "$PROJECT_DIR/crates/yuos-nearby/vendor/owlyd/LICENSE" \
    "$CORE_STAGE/usr/share/doc/yuos-core/vendor/owlyd/LICENSE"
install -m 755 "$APPROVAL_HELPER_BIN" "$CORE_STAGE/usr/local/bin/yuos-approval-helper"
# The administrator copy: polkit asks for an administrator's password before
# running it, and the helper reports that authentication by its own path.
install -m 755 "$APPROVAL_HELPER_BIN" "$CORE_STAGE/usr/local/bin/yuos-admin-approval-helper"
install -m 755 "$APP_RUNNER_BIN" "$CORE_STAGE/usr/local/bin/yuos-app-runner"
install -m 755 "$GUI_RUNNER_BIN" "$CORE_STAGE/usr/local/bin/yuos-gui-runner"
install -m 755 "$NOTIFICATION_PANEL_BIN" "$CORE_STAGE/usr/lib/yuos/bin/yuos-notification-panel"
install -m 755 "$APP_APT_HOOK_BIN" "$CORE_STAGE/usr/lib/yuos/bin/yuos-app-apt-hook"
install -Dm0644 "$PROJECT_DIR/tools/app_apt_metadata.py" \
    "$CORE_STAGE/usr/lib/yuos/app-apt-metadata.py"
install -m 755 "$SECURITY_FLOOR_BIN" "$CORE_STAGE/usr/lib/yuos/bin/yuos-security-floor"
install -m 755 "$SCRIPT_DIR/common/security-floor-hook" \
    "$CORE_STAGE/usr/lib/yuos/apt/security-floor-hook"
install -m 644 "$SCRIPT_DIR/common/50yuos-security-floor" \
    "$CORE_STAGE/etc/apt/apt.conf.d/50yuos-security-floor"

install -m 644 \
    "$PROJECT_DIR/rootfs/overlay/usr/share/polkit-1/actions/org.yuos.approval.policy" \
    "$CORE_STAGE/usr/share/polkit-1/actions/org.yuos.approval.policy"

YUOS_SEMANTIC_DAEMON_BIN="$(
    ensure_bin yuos-semantic-daemon yuos-semantic "${RUST_TARGET/-musl/-gnu}"
)" || { echo "error: yuos-semantic-daemon binary not built" >&2; exit 1; }
YUOS_SEMANTIC_CLI_BIN="$(
    ensure_bin yuos-semantic yuos-semantic "${RUST_TARGET/-musl/-gnu}"
)" || { echo "error: yuos-semantic binary not built" >&2; exit 1; }
echo "  :: yuos-semantic-daemon  <- $YUOS_SEMANTIC_DAEMON_BIN"
echo "  :: yuos-semantic         <- $YUOS_SEMANTIC_CLI_BIN"
install -m 755 "$YUOS_SEMANTIC_DAEMON_BIN" \
    "$CORE_STAGE/usr/local/bin/yuos-semantic-daemon"
install -m 755 "$YUOS_SEMANTIC_CLI_BIN" "$CORE_STAGE/usr/local/bin/yuos-semantic"

install -m 644 "$PROJECT_DIR/rootfs/overlay/etc/yuos/profile.sh" \
    "$CORE_STAGE/etc/yuos/profile.sh"
sed -i "s/YUOS_VERSION=\".*\"/YUOS_VERSION=\"$VERSION\"/" \
    "$CORE_STAGE/etc/yuos/profile.sh"

SDK_PY_SRC="$PROJECT_DIR/yuos-sdk/python/src/yuos_sdk"
if [ ! -d "$SDK_PY_SRC" ]; then
    echo "error: Python SDK source tree is required" >&2
    exit 1
fi
cp -a "$SDK_PY_SRC" "$CORE_STAGE/usr/lib/yuos/python/yuos_sdk"
python3 "$SCRIPT_DIR/native_runtime_assets.py" --root "$CORE_STAGE" \
    --launcher-binary "$LAUNCHER_BACKEND_BIN"
find "$CORE_STAGE/usr/lib/yuos/python" -name '__pycache__' -type d \
    -exec rm -rf {} + 2>/dev/null || true

USER_UNITS_SRC="$PROJECT_DIR/rootfs/features/systemd/overlay/usr/lib/systemd/user"
install -m 644 "$SYSTEM_UNITS_SRC/yuosd.service" \
    "$CORE_STAGE/usr/lib/systemd/system/yuosd.service"
NEARBY_ASSETS="$SCRIPT_DIR/yuos-core/nearby"
install -Dm0644 "$NEARBY_ASSETS/yuos-nearby-radio.service" \
    "$CORE_STAGE/usr/lib/systemd/system/yuos-nearby-radio.service"
install -Dm0644 "$NEARBY_ASSETS/io.github.t4t5.Owly.service" \
    "$CORE_STAGE/usr/share/dbus-1/system-services/io.github.t4t5.Owly.service"
install -Dm0644 "$NEARBY_ASSETS/io.github.t4t5.Owly.conf" \
    "$CORE_STAGE/usr/share/dbus-1/system.d/io.github.t4t5.Owly.conf"
install -Dm0644 "$NEARBY_ASSETS/90-yuos-nearby-unmanaged.conf" \
    "$CORE_STAGE/usr/lib/NetworkManager/conf.d/90-yuos-nearby-unmanaged.conf"
install -Dm0644 "$NEARBY_ASSETS/10-yuos-nearby-awdl0.link" \
    "$CORE_STAGE/usr/lib/systemd/network/10-yuos-nearby-awdl0.link"
install -m 644 "$USER_UNITS_SRC/yuos-recoll-index.service" \
    "$CORE_STAGE/usr/lib/systemd/user/yuos-recoll-index.service"
install -m 644 "$USER_UNITS_SRC/yuos-semantic.service" \
    "$CORE_STAGE/usr/lib/systemd/user/yuos-semantic.service"

# The graphical Agent owns its runtime dependencies, independently of Desktop.
AGENT_GUI_ELFS=()
for gui_bin in yuos-agent-ui yuos-agent-bridge yuos-ask-launcher; do
    GUI_PATH="$(ensure_agent_gui_bin "$gui_bin")" || {
        echo "error: $gui_bin binary not built" >&2; exit 1; }
    echo "  :: $gui_bin <- $GUI_PATH"
    install -m 755 "$GUI_PATH" "$CORE_STAGE/usr/local/bin/$gui_bin"
    AGENT_GUI_ELFS+=("-e$CORE_STAGE/usr/local/bin/$gui_bin")
done
if ! command -v dpkg-shlibdeps >/dev/null 2>&1; then
    echo "error: dpkg-shlibdeps is required to package the graphical Agent" >&2
    exit 1
fi
AGENT_DEPS_DIR="$(mktemp -d "$STAGE_DIR/agent-deps.XXXXXX")"
mkdir -p "$AGENT_DEPS_DIR/debian"
printf 'Source: yuos-core\n\nPackage: yuos-core\nArchitecture: any\nDescription: Yu OS Core\n' \
    > "$AGENT_DEPS_DIR/debian/control"
NATIVE_AGENT_DEPS="$(
    cd "$AGENT_DEPS_DIR"
    dpkg-shlibdeps -O "${AGENT_GUI_ELFS[@]}" \
        | sed -n 's/^shlibs:Depends=//p' \
        | sed -E 's/libc6 \(>= 2\.4[0-9][^)]*\)/libc6 (>= 2.39)/g'
)"
rm -r "$AGENT_DEPS_DIR"
if [ -z "$NATIVE_AGENT_DEPS" ]; then
    echo "error: graphical Agent dependency scan produced no dependencies" >&2
    exit 1
fi
render_control "$SCRIPT_DIR/yuos-core/control" "$CORE_STAGE/DEBIAN/control"
install -Dm755 "$PROJECT_DIR/tools/browser-chat-native-host" \
    "$CORE_STAGE/usr/lib/yuos/browser-chat-native-host"
cp -a "$PROJECT_DIR/desktop/agent/package/." "$CORE_STAGE/"

if [ -d "$PROJECT_DIR/skills" ]; then
    cp -a "$PROJECT_DIR/skills/." "$CORE_STAGE/usr/lib/yuos/skills/"
    find "$CORE_STAGE/usr/lib/yuos/skills" -type d -exec chmod 0755 {} +
    find "$CORE_STAGE/usr/lib/yuos/skills" -type f -exec chmod 0644 {} +
    while IFS= read -r -d '' entry; do
        git_mode="${entry%% *}"
        git_path="${entry#*$'\t'}"
        if [ "$git_mode" = "100755" ] && [ -f "$CORE_STAGE/usr/lib/yuos/$git_path" ]; then
            chmod 0755 "$CORE_STAGE/usr/lib/yuos/$git_path"
        fi
    done < <(git_readonly -C "$PROJECT_DIR" ls-files -z --stage -- skills 2>/dev/null || true)
fi

echo "  :: dpkg-deb --build yuos-core"
python3 "$PROJECT_DIR/scripts/app_packages.py" check \
    --variant agent --architecture "$DEB_ARCH" --stage "$CORE_STAGE" \
    --preinstall-policy stage >/dev/null
write_release_manifest yuos-core "$CORE_STAGE" "$DEB_ARCH"
render_security_preinst yuos-core "$CORE_STAGE"
mv "$CORE_STAGE/DEBIAN/preinst" "$CORE_STAGE/DEBIAN/preinst.security"
{
    cat "$SCRIPT_DIR/yuos-core/extension-identities.sh"
    sed '1d;$d' "$SCRIPT_DIR/yuos-core/preinst"
    tail -n +2 "$CORE_STAGE/DEBIAN/preinst.security"
} > "$CORE_STAGE/DEBIAN/preinst"
rm -f "$CORE_STAGE/DEBIAN/preinst.security"
chmod 0755 "$CORE_STAGE/DEBIAN/preinst"
$FAKEROOT "$DPKG_DEB" --root-owner-group "${DPKG_DEB_THREADS[@]}" --build "$CORE_STAGE" \
    "$OUT_DIR/yuos-core_${FILE_VERSION}_${DEB_ARCH}.deb" >/dev/null
fi

###############################################################################
# 2. yuos-base (architecture-independent Yu OS integration)
###############################################################################
if [ "$PACKAGE_SET" = "all" ] || [ "$PACKAGE_SET" = "base" ]; then
echo "===> staging yuos-base"
BASE_STAGE="$STAGE_DIR/yuos-base"
mkdir -p \
    "$BASE_STAGE/DEBIAN" \
    "$BASE_STAGE/etc/default" \
    "$BASE_STAGE/usr/lib/yuos/init" \
    "$BASE_STAGE/usr/lib/yuos/release-security" \
    "$BASE_STAGE/usr/lib/systemd/system" \
    "$BASE_STAGE/usr/local/bin"
chmod 0755 "$BASE_STAGE/DEBIAN"

render_control "$SCRIPT_DIR/yuos-base/control" "$BASE_STAGE/DEBIAN/control"
install -m 644 "$SCRIPT_DIR/yuos-base/conffiles" "$BASE_STAGE/DEBIAN/conffiles"
install -m 644 "$SCRIPT_DIR/yuos-base/triggers" "$BASE_STAGE/DEBIAN/triggers"
render_control "$SCRIPT_DIR/yuos-base/postinst" "$BASE_STAGE/DEBIAN/postinst"
chmod 0755 "$BASE_STAGE/DEBIAN/postinst"
install -m 755 "$SCRIPT_DIR/yuos-base/prerm" "$BASE_STAGE/DEBIAN/prerm"
install -m 755 "$SCRIPT_DIR/yuos-base/postrm" "$BASE_STAGE/DEBIAN/postrm"

install -m 755 "$PROJECT_DIR/rootfs/overlay/usr/local/bin/yuos-init" \
    "$BASE_STAGE/usr/local/bin/yuos-init"
install -m 755 "$PROJECT_DIR/rootfs/overlay/usr/lib/yuos/init/setup-home.sh" \
    "$BASE_STAGE/usr/lib/yuos/init/setup-home.sh"
install -m 755 "$PROJECT_DIR/rootfs/overlay/usr/lib/yuos/init/remove-home-overlay.sh" \
    "$BASE_STAGE/usr/lib/yuos/init/remove-home-overlay.sh"
install -m 644 "$SYSTEM_UNITS_SRC/yuos-home-setup.service" \
    "$BASE_STAGE/usr/lib/systemd/system/yuos-home-setup.service"
install -m 644 "$PROJECT_DIR/rootfs/features/systemd/overlay/etc/default/yuos-home" \
    "$BASE_STAGE/etc/default/yuos-home"

HARDWARE_SRC="$SCRIPT_DIR/yuos-base/hardware"
install -Dm0755 "$HARDWARE_SRC/yuos-hardware-setup" "$BASE_STAGE/usr/sbin/yuos-hardware-setup"
install -Dm0755 "$HARDWARE_SRC/yuos-driver-setup" "$BASE_STAGE/usr/lib/yuos/hw/yuos-driver-setup"
install -Dm0755 "$HARDWARE_SRC/import-board-firmware" "$BASE_STAGE/usr/sbin/yuos-import-board-firmware"
install -Dm0755 "$HARDWARE_SRC/yuos-qnn-run" "$BASE_STAGE/usr/bin/yuos-qnn-run"
install -Dm0755 "$HARDWARE_SRC/yuos-input-initramfs" \
    "$BASE_STAGE/usr/share/initramfs-tools/hooks/yuos-input"
install -Dm0644 "$HARDWARE_SRC/qualcomm-boot.sh" "$BASE_STAGE/usr/lib/yuos/hw/qualcomm-boot.sh"
install -Dm0755 "$HARDWARE_SRC/configure-qualcomm-boot" "$BASE_STAGE/usr/lib/yuos/hw/configure-qualcomm-boot"
install -Dm0755 "$HARDWARE_SRC/configure-romulus-resume" "$BASE_STAGE/usr/lib/yuos/hw/configure-romulus-resume"
install -Dm0755 "$HARDWARE_SRC/09_yuos_qualcomm" "$BASE_STAGE/etc/grub.d/09_yuos_qualcomm"
install -Dm0644 "$HARDWARE_SRC/69-yuos-hardware.rules" \
    "$BASE_STAGE/usr/lib/udev/rules.d/69-yuos-hardware.rules"
install -Dm0644 "$HARDWARE_SRC/99-yuos-hardware.quirks" \
    "$BASE_STAGE/usr/share/libinput/99-yuos-hardware.quirks"
install -Dm0644 "$HARDWARE_SRC/omarchy.LICENSE" \
    "$BASE_STAGE/usr/share/doc/yuos-base/omarchy-hardware.LICENSE"

echo "  :: dpkg-deb --build yuos-base"
write_release_manifest yuos-base "$BASE_STAGE" all
render_security_preinst yuos-base "$BASE_STAGE"
$FAKEROOT "$DPKG_DEB" --root-owner-group "${DPKG_DEB_THREADS[@]}" --build "$BASE_STAGE" \
    "$OUT_DIR/yuos-base_${FILE_VERSION}_all.deb" >/dev/null
fi

###############################################################################
# Done.
###############################################################################
# The signing material has done its job; drop the shell-local copy.
unset RELEASE_SECURITY_PASSPHRASE
echo ""
echo ":: produced:"
ls -1 "$OUT_DIR"/*.deb | sed 's|^|     |'
