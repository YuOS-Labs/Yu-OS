#!/usr/bin/env bash
# Exercise the Store's staging wrapper with deterministic success and cleanup errors.
# Use the actual directory creation in a temporary sandbox. Stub only the removal.
set -euo pipefail
[[ $(uname -s) == Linux && $EUID -ne 0 ]]
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
python3 - "${1:-.}" "$out" <<'PY'
from pathlib import Path
import sys
src=(Path(sys.argv[1])/'core/src/yuosd/app_store/apt.rs').read_text()
start=src.index('const STAGING_UNAVAILABLE:')
end=src.index('\n}',src.index('async fn with_staging<',start))+2
wrapper=src[start:end]
assert wrapper.count('std::fs::remove_dir_all(root)') == 1
(Path(sys.argv[2])/'wrapper.rs').write_text(wrapper.replace('std::fs::remove_dir_all(root)','cleanup(root)'))
PY
cat > "$out/verify.rs" <<'RS'
mod staging {
use std::path::Path;
use std::task::{Context, Poll, Waker};
use std::future::Future;
include!("wrapper.rs");

fn cleanup(root: &Path) -> std::io::Result<()> {
    assert!(root.is_dir());
    if root.starts_with(std::env::current_dir().unwrap().join("removed")) {
        return std::fs::remove_dir_all(root);
    }
    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "/private/fixture"))
}

#[test]
fn verification_error_hides_staging_location_for_both_cleanup_outcomes() {
    let id = "fb0123456789abcdef0123456789abcd";
    for (parent, failed) in [("removed", false), ("retained", true)] {
        let base = std::env::current_dir().unwrap().join(parent);
        std::fs::create_dir(&base).unwrap();
        let path = base.join(id);
        let error = format!("verification failed at {}/archives/meta.json (request {id})", path.display());
        let mut work = std::pin::pin!(with_staging(&path, async { Err::<(),_>(error) }));
        let Poll::Ready(Err(message)) = work.as_mut().poll(&mut Context::from_waker(Waker::noop()))
            else { panic!("expected failed work") };
        assert_eq!(path.exists(), failed);
        assert_eq!(staging_unavailable(&message), failed);
        assert_eq!(message.contains("cleanup failed"), failed);
        assert!(message.contains("verification failed"));
        assert!(!message.contains(base.to_str().unwrap()));
        assert!(!message.contains(id));
        assert!(!message.contains("/private/fixture"));
    }
}

#[test]
fn cleanup_failure_keeps_both_errors_without_paths() {
    let path=Path::new("request");
    let mut work=std::pin::pin!(with_staging(path,async {Err::<(),_>("planning failed".to_owned())}));
    let Poll::Ready(Err(message))=work.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        else { panic!("expected failed cleanup") };
    assert!(message.contains("planning failed") && message.contains("cleanup failed"));
    assert!(!message.contains("/private/fixture"));
    assert!(staging_unavailable(&message));
    assert!(!staging_unavailable("planning failed"));
}
}
RS
rustc --edition 2024 --test "$out/verify.rs" -o "$out/check"
(cd "$out" && ./check --test-threads=1)
