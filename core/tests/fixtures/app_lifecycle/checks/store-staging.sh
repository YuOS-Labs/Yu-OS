#!/usr/bin/env bash
# Offline check of the actual store simulation-to-staging block. No APT or package state.
set -euo pipefail
[[ $(uname -s) == Linux && $EUID -ne 0 ]]
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT

# Keep the production parser and control flow intact. Only the I/O is synthetic.
# Refuse to run if a source boundary moves or becomes ambiguous.
python3 - "$out" <<'PY'
from pathlib import Path
import sys

out = Path(sys.argv[1])
src = Path('core/src/yuosd/app_store/apt.rs').read_text()

def after(text, marker):
    if text.count(marker) != 1:
        raise ValueError(f'expected one {marker!r}')
    return text.split(marker)[1]

parser = 'fn check_simulation(' + after(src, 'fn check_simulation(').split('\n}', 1)[0] + '\n}\n'
prepare = after(src, 'pub(super) async fn prepare(').split('\n}', 1)[0]
block = after(prepare, 'let root = directory(id)?;')
end = 'let cache = root.join("archives");'
after(block, end)
(out / 'parser.rs').write_text(parser)
prefix = block.split(end)[0]
if 'with_staging(' in prefix:
    marker = 'with_staging(&root, async {'
    assert prefix.count(marker) == 1
    work = after(prefix, marker)
    assert 'secure_directory(&root, 0o755)?;' in work
    prefix = prefix.split(marker)[0] + 'secure_directory(&root, 0o755)?;'
(out / 'preflight.rs').write_text('{' + prefix + '\n}\n')
PY

cat > "$out/test.rs" <<'RS'
use std::task::{Context, Poll, Waker};
include!("parser.rs");

struct Output { stdout: Vec<u8> }

fn exercise(simulated: Result<&[u8], String>, digest: Result<u8, String>, expected: bool) {
    let before = 1u8;
    let selected = ();
    let root = ();
    let simulation_arguments = |()| ();
    let run = |_: &str, (), _: Option<()>, _: Option<()>| async move {
        simulated.map(|s| Output { stdout: s.to_vec() })
    };
    let status_digest = || digest;
    let mut writes = 0;
    let mut secure_directory = |_: &(), _: u32| -> Result<(), String> {
        writes += 1;
        Ok(())
    };
    let result = {
        let mut future = std::pin::pin!(async {
            include!("preflight.rs");
            Ok::<(), String>(())
        });
        let Poll::Ready(result) = future.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        else { panic!("unexpected pending I/O") };
        result
    };
    assert_eq!(writes, usize::from(expected));
    assert_eq!(result.is_ok(), expected, "{result:?}");
}

#[test]
fn simulation_failure_prevents_staging() {
    exercise(Err("simulator unavailable".into()), Ok(1), false);
    for text in [" \n\t\r ", "Inst example\nRemv other", " Purg example"] {
        exercise(Ok(text.as_bytes()), Ok(1), false);
    }
}

#[test]
fn changed_or_unreadable_state_prevents_staging() {
    exercise(Ok(b"Inst example"), Ok(2), false);
    exercise(Ok(b"Inst example"), Err("state unavailable".into()), false);
}

#[test]
fn unchanged_state_reaches_first_directory() {
    exercise(Ok(b"Inst example"), Ok(1), true);
}
RS
rustc --edition 2024 --test "$out/test.rs" -o "$out/check"
"$out/check" --test-threads=1
