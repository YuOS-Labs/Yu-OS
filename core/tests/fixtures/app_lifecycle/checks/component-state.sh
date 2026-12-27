#!/usr/bin/env bash
# Compile the production profile modules and durability helper in a private Linux tree.
set -euo pipefail
# Run from the repository root with Rust and the cached dependencies available.
src=core/src/yuosd/package_transactions/backend/protection
unit=core/test/unit/yuosd/package_transactions/backend/protection
rustfmt --check --edition 2021 "$src/profile_store.rs" "$unit/profile_store.rs"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cp --parents "$src"/{manifest,profile,expectations,profile_store}.rs \
    "$unit"/{manifest,profile,expectations,profile_store,installation,candidate,settlement,missing,residual}.rs core/src/agent/util.rs \
    core/test/unit/agent/util.rs "$out/"
# Use the actual storage mode setter and test env guard without unrelated broker fixtures.
{
    printf '%s\n' 'use std::{fs, io, path::Path, os::unix::fs::PermissionsExt};'
    sed -n '/^pub fn set_private_file(/,/^}/p' core/src/storage.rs
} > "$out/core/src/storage.rs"
{
    printf '%s\n' 'use std::{sync::{Mutex, MutexGuard}, ffi::OsString};'
    sed -n '/^static ENV_LOCK:/,/^}/p; /^pub(crate) struct TestEnvVarGuard {/,/^}/p; /^impl TestEnvVarGuard {/,/^}/p; /^impl Drop for TestEnvVarGuard {/,/^}/p' core/test/unit/test_env.rs
} > "$out/core/src/test_env.rs"
cat > "$out/core/src/verify.rs" <<'EOF'
mod agent { pub mod util; }
mod storage;
mod test_env;
#[path = "yuosd/package_transactions/backend/protection/mod.rs"]
mod protection;
EOF
printf 'mod manifest;\nmod profile;\nmod expectations;\nmod profile_store;\n' > "$out/$src/mod.rs"
for module in inventory rollback reconcile; do
    rustfmt --check --edition 2024 "$src/$module.rs" "$unit/$module.rs"
    cp --parents "$src/$module.rs" "$unit/$module.rs" "$out/"
    printf 'mod %s;\n' "$module" >> "$out/$src/mod.rs"
done
cat > "$out/core/Cargo.toml" <<'EOF'
[package]
name = "yuos-profile-store-check"
edition = "2021"
version = "0.0.0"

[lib]
path = "src/verify.rs"

[dependencies]
libc = "=0.2.186"
serde = { version = "=1.0.228", features = ["derive"] }
serde_json = { version = "=1.0.149", features = ["arbitrary_precision"] }
uuid = { version = "=1.23.1", features = ["v4", "serde"] }

[dev-dependencies]
tempfile = "=3.27.0"
EOF
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/target}"
timeout 120 cargo test --offline --manifest-path "$out/core/Cargo.toml" --lib -- \
    --test-threads=1 | tee "$out/log"
for case_name in first_read round_trip interrupted_first_write lost_record corrupt_record unsafe_paths \
    shared_files_are_rejected recovery_after_failed_replacement evidence_survives_interrupted_save \
    evidence_read_error_is_visible failed_write; do
    grep -Fxq "test protection::profile_store::tests::store_$case_name ... ok" "$out/log"
done
grep -q '0 failed; 0 ignored' "$out/log"
grep -q 'test result: ok. 80 passed; 0 failed; 0 ignored' "$out/log"
[[ $(grep -c '^test protection::reconcile::tests::.* \.\.\. ok$' "$out/log") == 6 ]]
