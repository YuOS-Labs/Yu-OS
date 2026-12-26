use super::super::{
    expectations::Profile,
    manifest::Component::{self, Base, Core, Desktop},
    profile::{Health, Mark},
    profile_store::Origin,
};
use super::reconcile;

const OTHER: &[u8] = b"helium-bin\t2\tamd64\tinstalled\t\t\t\t\n";
const LIVE: &[u8] = b"yuos-desktop\t1\tamd64\tinstalled\thelium-bin (>=1)\tyuos-base\t\t\n";
const RESIDUAL: &[u8] = b"yuos-desktop\t1\tamd64\tconfig-files\t\t\t\t\n";
const TX: &str = "0123456789abcdef0123456789abcdef";

fn unexpected_history() -> Result<Vec<Component>, String> {
    panic!("rollback is first-scan evidence only")
}
fn manifest(pkg: &str) -> Result<Option<Component>, String> {
    Ok(Some(match pkg {
        "yuos-core" => Core,
        "yuos-base" => Base,
        "yuos-desktop" | "yuos-desktop-ubuntu" => Desktop,
        _ => panic!("unexpected provider {pkg}"),
    }))
}
fn unexpected_manifest(pkg: &str) -> Result<Option<Component>, String> {
    panic!("no provider present for {pkg}")
}

#[test]
fn first_scan_and_history() {
    let saved = Profile::default();
    let empty = reconcile(
        &saved,
        Origin::New,
        OTHER,
        || Ok(vec![]),
        unexpected_manifest,
    )
    .unwrap();
    assert_eq!(empty.health(Desktop), Health::Absent);
    assert_eq!(empty.profile.mark(Desktop), Mark::Never);
    let known = reconcile(
        &saved,
        Origin::New,
        OTHER,
        || Ok(vec![Desktop]),
        unexpected_manifest,
    )
    .unwrap();
    assert_eq!(known.health(Desktop), Health::Unknown);
    assert_eq!(known.profile.mark(Desktop), Mark::Unconfirmed);
    assert_eq!(known.profile.mark(Core), Mark::Never);
    assert!(
        reconcile(
            &saved,
            Origin::New,
            OTHER,
            || Err("read error".into()),
            unexpected_manifest
        )
        .is_err()
    );
    assert_eq!(saved, Profile::default());
}

#[test]
fn damage_keeps_both_types_of_dependency() {
    for status in [
        "half-installed",
        "unpacked",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
    ] {
        let row =
            format!("yuos-desktop-ubuntu\t1\tamd64\t{status}\thelium-bin:amd64\tyuos-base\t\t\n");
        let s = reconcile(
            &Profile::unconfirmed(),
            Origin::Damaged,
            row.as_bytes(),
            unexpected_history,
            manifest,
        )
        .unwrap();
        assert_eq!(s.health(Desktop), Health::Damaged);
        assert_eq!(s.health(Core), Health::Unknown);
        assert_eq!(s.profile.mark(Desktop), Mark::Expected);
        assert!(s.profile.requires(Desktop, "helium-bin"));
        assert!(s.profile.requires(Desktop, "yuos-base"));
    }
}

#[test]
fn both_desktops_are_checked() {
    let extra = b"yuos-desktop-ubuntu\t2\tamd64\tunpacked\tweb-runtime\t\t\t\n";
    let rows = [LIVE, extra].concat();
    let mut verified = Vec::new();
    let s = reconcile(
        &Profile::default(),
        Origin::Ready,
        &rows,
        unexpected_history,
        |pkg| {
            verified.push(pkg.to_owned());
            manifest(pkg)
        },
    )
    .unwrap();
    verified.sort();
    assert_eq!(verified, ["yuos-desktop", "yuos-desktop-ubuntu"]);
    assert_eq!(s.health(Desktop), Health::Ok);
    assert!(s.profile.requires(Desktop, "helium-bin"));
    assert!(s.profile.requires(Desktop, "web-runtime"));
}

#[test]
fn bad_evidence_cannot_replace_the_profile() {
    let saved = Profile::default();
    let rows = [LIVE, b"yuos-base\t1\tamd64\tinstalled\t\t\t\t\n"].concat();
    for answer in [Ok(None), Ok(Some(Core)), Err("read error".into())] {
        assert!(
            reconcile(&saved, Origin::Ready, &rows, unexpected_history, |pkg| {
                if pkg == "yuos-base" {
                    answer.clone()
                } else {
                    manifest(pkg)
                }
            })
            .is_err()
        );
    }
    assert!(
        reconcile(
            &saved,
            Origin::Ready,
            b"partial",
            unexpected_history,
            unexpected_manifest
        )
        .is_err()
    );
    assert_eq!(saved, Profile::default());
}

#[test]
fn missing_then_retired_then_reinstalled() {
    let mut saved = reconcile(
        &Profile::default(),
        Origin::Ready,
        LIVE,
        unexpected_history,
        manifest,
    )
    .unwrap()
    .profile;
    for i in 0..10 {
        let bytes = if i % 2 == 0 { OTHER } else { RESIDUAL };
        let s = reconcile(
            &saved,
            Origin::Ready,
            bytes,
            unexpected_history,
            unexpected_manifest,
        )
        .unwrap();
        assert_eq!(s.health(Desktop), Health::Missing);
        assert!(s.profile.requires(Desktop, "helium-bin"));
        saved = Profile::decode(&s.profile.encode().unwrap()).unwrap();
    }
    saved.retire(Desktop, &["config-files"]).unwrap();
    for _ in 0..10 {
        let s = reconcile(
            &saved,
            Origin::Ready,
            RESIDUAL,
            unexpected_history,
            unexpected_manifest,
        )
        .unwrap();
        assert_eq!(s.health(Desktop), Health::Absent);
        assert_eq!(s.profile.mark(Desktop), Mark::Retired);
        assert!(!s.profile.requires(Desktop, "helium-bin"));
        saved = Profile::decode(&s.profile.encode().unwrap()).unwrap();
    }
    let s = reconcile(&saved, Origin::Ready, LIVE, unexpected_history, manifest).unwrap();
    assert_eq!(s.health(Desktop), Health::Ok);
    assert!(s.profile.requires(Desktop, "helium-bin"));
    assert_eq!(saved.mark(Desktop), Mark::Retired);
}

#[test]
fn unfinished_transaction_survives_observation() {
    let mut saved = Profile::default();
    saved.begin(TX, "yuos-desktop", &["old-runtime"]).unwrap();
    let mut s = reconcile(
        &saved,
        Origin::Interrupted,
        LIVE,
        unexpected_history,
        manifest,
    )
    .unwrap();
    assert!(s.profile.requires(Desktop, "old-runtime"));
    assert!(s.profile.requires(Desktop, "helium-bin"));
    assert!(s.profile.retire(Desktop, &[]).is_err());
    s.profile.finish(TX, Desktop, false).unwrap();
    assert_eq!(s.profile.mark(Desktop), Mark::Expected);
    assert!(s.profile.requires(Desktop, "helium-bin"));
}
