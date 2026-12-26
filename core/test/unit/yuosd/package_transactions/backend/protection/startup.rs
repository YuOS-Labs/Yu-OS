use super::super::{
    expectations::Profile, manifest::Component, profile_store::Origin, reconcile::reconcile,
};
use super::{enabled, refresh};
use std::cell::Cell;
use std::path::Path;

#[test]
fn startup_system_only() {
    let path = Path::new("/run/yuos/yuosd.sock");
    assert!(enabled(0, path));
    assert!(!enabled(1000, path));
    assert!(!enabled(0, Path::new("/tmp/yuosd.sock")));
    assert!(!enabled(0, Path::new("/run/yuos/other.sock")));
}

struct Guard<'a>(&'a Cell<bool>);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        assert!(self.0.replace(false));
    }
}

#[tokio::test]
async fn startup_order() {
    let held = Cell::new(false);
    let writes = Cell::new(0);
    refresh(
        || {
            assert!(!held.replace(true));
            Ok(Guard(&held))
        },
        || async {
            tokio::task::yield_now().await;
            assert!(held.get());
            reconcile(
                &Profile::default(),
                Origin::New,
                b"yuos-desktop\t1\tamd64\thalf-installed\thelium-bin\t\t\t\n",
                || Ok(vec![]),
                |_| Ok(Some(Component::Desktop)),
            )
        },
        |profile| {
            assert!(held.get());
            assert!(profile.requires(Component::Desktop, "helium-bin"));
            writes.set(writes.get() + 1);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert!(!held.get());
    assert_eq!(writes.get(), 1);
}

#[tokio::test]
async fn startup_no_fallback() {
    for fail in 0..3 {
        let reads = Cell::new(0);
        let writes = Cell::new(0);
        let error = refresh(
            || {
                if fail == 0 {
                    Err("secret-lock".to_string())
                } else {
                    Ok(())
                }
            },
            || async {
                reads.set(reads.get() + 1);
                if fail == 1 {
                    return Err("secret-read".to_string());
                }
                reconcile(
                    &Profile::default(),
                    Origin::New,
                    b"editor\t1\tamd64\tinstalled\t\t\t\t\n",
                    || Ok(vec![]),
                    |_| panic!(),
                )
            },
            |_| {
                writes.set(writes.get() + 1);
                Err("secret-store".to_string())
            },
        )
        .await
        .unwrap_err();
        assert!(!error.is_empty() && !error.contains("secret"));
        assert_eq!(reads.get(), i32::from(fail > 0));
        assert_eq!(writes.get(), i32::from(fail > 1));
    }
}
