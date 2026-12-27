#!/usr/bin/env bash
# Compile the production controller check through the first staging call with fake I/O.
set -euo pipefail
[[ $(uname -s) == Linux && $EUID -ne 0 ]]
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT

PYTHONOPTIMIZE=0 python3 - "$out" <<'PY'
from pathlib import Path
import sys

source = Path('core/src/yuosd/package_transactions/backend.rs').read_text()
prepare = source.split('pub(super) async fn prepare(', 1)[1].split('\n}', 1)[0]
start = prepare.index('\n', prepare.index('let controller_packages ='))
end = prepare.index('let directory = apt::directory(id)?;')
body = prepare[start:end]
assert prepare.index('let before = apt::status_digest()?;') < prepare.index('simulation_arguments(') < start
assert prepare.index('app_store::initialize()') > start
assert body.index('controller_packages.iter()') < body.index('apt::status_digest()') < body.index('app_store::initialize()')
Path(sys.argv[1], 'guard.rs').write_text('{' + body + '\n}\n')
PY

cat > "$out/test.rs" <<'RS'
mod apt {
    pub fn status_digest() -> Result<u8, String> {
        Ok(1)
    }
}

mod app_store {
    use std::cell::Cell;
    thread_local! { pub static CALLS: Cell<u32> = const { Cell::new(0) }; }

    pub fn initialize() -> Result<(), String> {
        CALLS.set(CALLS.get() + 1);
        Ok(())
    }
}

fn prepare(before: u8, package: &str) -> Result<(), String> {
    struct Action { package: String }
    let actions = [Action { package: package.into() }];
    let controller_packages = ["controller:amd64"];
    include!("guard.rs");
    Ok(())
}

#[test]
fn drift_stops_before_initialization() {
    assert!(prepare(2, "example").is_err());
    assert_eq!(app_store::CALLS.get(), 0);
}

#[test]
fn controller_cannot_be_replaced_even_with_unchanged_state() {
    assert!(prepare(1, "controller").is_err());
    assert_eq!(app_store::CALLS.get(), 0);
}

#[test]
fn unchanged_state_initializes_once() {
    prepare(1, "example").unwrap();
    assert_eq!(app_store::CALLS.get(), 1);
}
RS
rustc --edition 2024 --test "$out/test.rs" -o "$out/check"
"$out/check" --test-threads=1
