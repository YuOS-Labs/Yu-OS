use super::super::{
    expectations::Profile,
    manifest::Component::{Base, Desktop},
    profile::Mark,
    profile_store::Origin,
    reconcile::reconcile,
};
use super::retire_with;
use std::cell::Cell;
const OTHER: &[u8] = b"editor\t1\tamd64\tinstalled\t\t\t\t\n";
const CFG: &[u8] = b"yuos-desktop\t1\tamd64\tconfig-files\t\t\t\t\n";
const TX: &str = "0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn retirement_reject_present_and_pending() {
    for status in [
        "installed",
        "unpacked",
        "triggers-pending",
        "triggers-awaited",
        "half-installed",
        "half-configured",
    ] {
        let data = format!(
            "yuos-desktop\t1\tamd64\tconfig-files\t\t\t\t\nyuos-desktop-ubuntu\t1\tamd64\t{status}\thelium-bin\t\t\t\n"
        );
        let p = reconcile(
            &Profile::default(),
            Origin::Ready,
            data.as_bytes(),
            || panic!(),
            |_| Ok(Some(Desktop)),
        )
        .unwrap();
        assert!(
            retire_with(Desktop, || async { Ok(p) }, |_| panic!())
                .await
                .is_err()
        );
    }
    for pending in [false, true] {
        let mut p = Profile::default();
        if pending {
            p.begin(TX, "yuos-desktop", &["helium-bin"]).unwrap();
        }
        let snap = reconcile(&p, Origin::Ready, OTHER, || panic!(), |_| panic!()).unwrap();
        assert!(
            retire_with(Desktop, || async { Ok(snap) }, |_| panic!())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn retirement_keep_other_components() {
    for data in [CFG, OTHER] {
        let mut p = Profile::default();
        p.observe(
            Desktop,
            &[("yuos-desktop", "installed", &["helium-bin"])],
            false,
        )
        .unwrap();
        p.begin(TX, "yuos-base", &["liba"]).unwrap();
        let calls = Cell::new(0);
        retire_with(
            Desktop,
            || async { reconcile(&p, Origin::Ready, data, || panic!(), |_| panic!()) },
            |q| {
                calls.set(calls.get() + 1);
                assert_eq!(q.mark(Desktop), Mark::Retired);
                assert!(!q.requires(Desktop, "helium-bin"));
                assert!(q.requires(Base, "liba"));
                let mut r = Profile::decode(&q.encode()?)?;
                r.finish_batch(TX, true)?;
                assert_eq!(r.mark(Base), Mark::Never);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(calls.get(), 1);
    }
}

#[tokio::test]
async fn retirement_propagate_failures() {
    let err = retire_with(
        Desktop,
        || async { Err("private-read".to_string()) },
        |_| panic!(),
    )
    .await
    .unwrap_err();
    assert!(!err.is_empty() && !err.contains("private"));
    let hit = Cell::new(false);
    let err = retire_with(
        Desktop,
        || async {
            reconcile(
                &Profile::default(),
                Origin::Ready,
                CFG,
                || panic!(),
                |_| panic!(),
            )
        },
        |_| {
            hit.set(true);
            Err("private-save".into())
        },
    )
    .await
    .unwrap_err();
    assert!(hit.get() && !err.is_empty() && !err.contains("private"));
}
