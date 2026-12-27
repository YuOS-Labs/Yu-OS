use super::{Component, retire_authorized};
use std::cell::Cell;

#[tokio::test]
async fn maintenance_strict_ids() {
    for id in [
        "",
        "Desktop",
        "desktop ",
        "yuos-desktop",
        "../core",
        "core:amd64",
        "base\n",
    ] {
        let r = retire_authorized(
            id,
            || async { panic!("authorized invalid id") },
            || -> Result<(), String> { panic!("locked invalid id") },
            |_| async { panic!("retired invalid id") },
        )
        .await;
        assert!(r.is_err());
    }
}

struct Guard<'a>(&'a Cell<u8>);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        assert_eq!(self.0.replace(4), 3);
    }
}

#[tokio::test]
async fn maintenance_order() {
    for (id, component) in [
        ("core", Component::Core),
        ("base", Component::Base),
        ("desktop", Component::Desktop),
    ] {
        let step = &Cell::new(0);
        retire_authorized(
            id,
            || async {
                assert_eq!(step.replace(1), 0);
                Ok(())
            },
            || {
                assert_eq!(step.replace(2), 1);
                Ok(Guard(step))
            },
            |c| async move {
                assert_eq!(c, component);
                tokio::task::yield_now().await;
                assert_eq!(step.replace(3), 2);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(step.get(), 4);
    }
}

#[tokio::test]
async fn maintenance_stop() {
    for failed in 1..=3 {
        let step = Cell::new(0);
        let run = |n| {
            assert_eq!(step.replace(n), n - 1);
            if failed == n {
                Err("private".to_string())
            } else {
                Ok(())
            }
        };
        let e = retire_authorized("base", || async { run(1) }, || run(2), |_| async { run(3) })
            .await
            .unwrap_err();
        assert!(!e.is_empty() && !e.contains("private"));
        assert_eq!(step.get(), failed);
    }
}
