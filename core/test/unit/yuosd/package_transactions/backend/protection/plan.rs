use super::super::{
    Action,
    expectations::Profile,
    manifest::Component,
    profile_store::Origin,
    reconcile::{Snapshot, reconcile},
};
use super::check_plan;

fn snapshot(mark: &str) -> Snapshot {
    let mut profile = Profile::default();
    match mark {
        "retired" => profile
            .retire(Component::Desktop, &["config-files"])
            .unwrap(),
        "missing" => profile
            .observe(
                Component::Desktop,
                &[("yuos-desktop", "installed", &["helium-bin"])],
                false,
            )
            .unwrap(),
        "unknown" => (),
        _ => panic!(),
    }
    reconcile(
        &profile,
        Origin::Ready,
        b"yuos-desktop:amd64\t1\tamd64\tconfig-files\t\t\t\tsame\n",
        || panic!(),
        |_| panic!(),
    )
    .unwrap()
}

fn remove(package: &str) -> Action {
    Action {
        package: package.into(),
        old_version: None,
        old_architecture: None,
        version: None,
        architecture: None,
        query: format!("{package}:amd64"),
        purge: true,
    }
}

#[test]
fn plan_requires_exact_retired_purge() {
    let snap = snapshot("retired");
    let before = snap.clone();
    let desktop = remove("yuos-desktop");
    let targets = &["yuos-desktop:amd64"];
    check_plan(Some(&snap), std::slice::from_ref(&desktop), targets).unwrap();
    let mut unqualified = desktop.clone();
    unqualified.query = desktop.package.clone();
    check_plan(Some(&snap), &[unqualified], &["yuos-desktop"]).unwrap();
    for row in [
        Action {
            purge: false,
            ..desktop.clone()
        },
        Action {
            query: "yuos-desktop:arm64".into(),
            ..desktop.clone()
        },
        Action {
            old_architecture: Some("arm64".into()),
            ..desktop.clone()
        },
        Action {
            query: "yuos-base:amd64".into(),
            ..desktop.clone()
        },
        remove("yuos-desktop-ubuntu"),
        remove("yuos-app-browser"),
    ] {
        assert!(check_plan(Some(&snap), &[row], targets).is_err());
    }
    assert!(check_plan(Some(&snap), &[desktop.clone(), desktop.clone()], targets).is_err());
    assert!(check_plan(Some(&snap), &[desktop], &["yuos-desktop:arm64"]).is_err());
    assert_eq!(snap, before);
}

#[test]
fn plan_checks_entire_batch() {
    let snap = snapshot("retired");
    let mut rows = [
        remove("yuos-desktop"),
        remove("yuos-core"),
        remove("yuos-base"),
        remove("editor"),
    ];
    let direct = check_plan(Some(&snap), &rows, &["yuos-desktop", "yuos-core"]).unwrap_err();
    assert!(direct.starts_with("PROTECTED_DIRECT:") && direct.contains("yuos-core"));
    rows.reverse();
    assert_eq!(
        check_plan(Some(&snap), &rows, &["yuos-core", "yuos-desktop"]).unwrap_err(),
        direct
    );
    let indirect = check_plan(Some(&snap), &rows, &["editor"]).unwrap_err();
    assert!(indirect.starts_with("PROTECTED_DEPENDENCY:") && indirect.contains("yuos-base"));
    check_plan(Some(&snap), &[remove("helium-bin")], &["helium-bin"]).unwrap();
    let missing = snapshot("missing");
    assert!(
        check_plan(
            Some(&missing),
            &[remove("editor"), remove("helium-bin")],
            &["editor"]
        )
        .unwrap_err()
        .starts_with("PROTECTED_DEPENDENCY:")
    );
}

#[test]
fn plan_protects_desktop_dependencies_across_incomplete_states() {
    let other = "helium-bin\t1\tamd64\tinstalled\t\t\t\t\n";
    let read = |profile: &Profile, rows: &str| {
        reconcile(
            profile,
            Origin::Ready,
            rows.as_bytes(),
            || panic!(),
            |_| Ok(Some(Component::Desktop)),
        )
        .unwrap()
    };
    let standalone = read(&Profile::default(), other);
    check_plan(Some(&standalone), &[remove("helium-bin")], &["helium-bin"]).unwrap();
    for package in ["yuos-desktop", "yuos-desktop-ubuntu"] {
        let row = |state: &str| format!("{other}{package}\t1\tamd64\t{state}\thelium-bin\t\t\t\n");
        let saved = read(&Profile::default(), &row("installed")).profile;
        for state in [
            "half-installed",
            "unpacked",
            "half-configured",
            "triggers-awaited",
            "triggers-pending",
            "config-files",
            "absent",
        ] {
            let rows = match state {
                "absent" => other.to_owned(),
                "config-files" => format!("{other}{package}\t1\tamd64\tconfig-files\t\t\t\t\n"),
                _ => row(state),
            };
            let snap = read(&saved, &rows);
            let err =
                check_plan(Some(&snap), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
            assert!(
                err.starts_with("PROTECTED_DEPENDENCY:"),
                "{package} {state}: {err}"
            );
            let repair = Action {
                version: Some("2".into()),
                architecture: Some("amd64".into()),
                purge: false,
                ..remove(package)
            };
            check_plan(Some(&snap), &[repair], &[]).unwrap();
        }
    }
}

#[test]
fn plan_unknown_only_blocks_removals() {
    let unknown = snapshot("unknown");
    for evidence in [None, Some(&unknown)] {
        let msg = check_plan(evidence, &[remove("private-fixture")], &[]).unwrap_err();
        assert!(msg.starts_with("PROTECTION_UNKNOWN:") && !msg.contains("private-fixture"));
        let upgrade = Action {
            version: Some("2".into()),
            architecture: Some("amd64".into()),
            purge: false,
            ..remove("yuos-core")
        };
        check_plan(evidence, &[upgrade], &[]).unwrap();
        check_plan(evidence, &[], &[]).unwrap();
    }
}

include!("current_plan.rs");
include!("hook_plan.rs");
