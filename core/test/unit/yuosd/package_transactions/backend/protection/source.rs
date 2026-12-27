use super::super::super::Action;
use super::super::{
    expectations::Profile, manifest::Component, plan::check_plan, profile::Health, profile::Mark,
    profile_store::Origin,
};
use super::collect;

const ROWS:&[u8]=b"yuos-desktop\t1\tamd64\thalf-installed\thelium-bin\t\t\t\nyuos-base\t1\tamd64\tconfig-files\t\t\t\t\neditor\t2\tamd64\tinstalled\t\t\t\t\n";

#[tokio::test]
async fn source_checks_only_present_packages() {
    let calls = std::cell::Cell::new(0);
    let s = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(ROWS.to_vec()) },
        |path: std::path::PathBuf| {
            assert_eq!(
                path,
                std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
            );
            calls.set(calls.get() + 1);
            async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
        },
        || Ok(vec![Component::Core]),
        |name: &str, owners: &[String]| {
            assert_eq!(name, "yuos-desktop");
            assert_eq!(owners, ["yuos-desktop:amd64"]);
            Ok(Some(Component::Desktop))
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(s.health(Component::Desktop), Health::Damaged);
    assert_eq!(s.health(Component::Core), Health::Unknown);
    assert!(s.profile.requires(Component::Desktop, "helium-bin"));
}

#[tokio::test]
async fn source_errors_are_not_empty_observations() {
    for fail in 0..6 {
        let marker = "private-source-text";
        let res = collect(
            || {
                if fail == 0 {
                    Err(marker.to_string())
                } else {
                    Ok((Profile::default(), Origin::New))
                }
            },
            || async {
                match fail {
                    1 => Err(marker.to_string()),
                    2 => Ok(marker.as_bytes().to_vec()),
                    _ => Ok(ROWS.to_vec()),
                }
            },
            |_| async {
                if fail == 3 {
                    Err(marker.to_string())
                } else {
                    Ok(vec!["yuos-desktop".to_string()])
                }
            },
            || {
                if fail == 4 {
                    Err(marker.to_string())
                } else {
                    Ok(vec![])
                }
            },
            |_, _| {
                if fail == 5 {
                    Err(marker.to_string())
                } else {
                    Ok(Some(Component::Desktop))
                }
            },
        )
        .await;
        let err = res.unwrap_err();
        assert!(
            !err.is_empty() && !err.contains(marker),
            "case {fail}: {err}"
        );
    }
}

#[tokio::test]
async fn source_does_not_consult_history_on_restart() {
    let s = collect(
        || Ok((Profile::default(), Origin::Ready)),
        || async { Ok(b"editor\t1\tamd64\tinstalled\t\t\t\t\n".to_vec()) },
        |_| async { panic!("no owner lookup expected") },
        || panic!("no rollback read expected"),
        |_, _| panic!("no manifest expected"),
    )
    .await
    .unwrap();
    assert_eq!(s.health(Component::Desktop), Health::Absent);
}

const HELIUM: &[u8] = b"helium-bin\t2\tamd64\tinstalled\t\t\t\t\n";
const DESKTOP_INSTALLED: &[u8] =
    b"helium-bin\t2\tamd64\tinstalled\t\t\t\t\nyuos-desktop\t1\tamd64\tinstalled\thelium-bin\t\t\t\n";
const DESKTOP_RESIDUAL: &[u8] = b"yuos-desktop\t1\tamd64\tconfig-files\t\t\t\t\n";
const OTHER_DESKTOP_INSTALLED: &[u8] =
    b"helium-bin\t2\tamd64\tinstalled\t\t\t\t\nyuos-desktop-ubuntu\t1\tamd64\tinstalled\thelium-bin\t\t\t\n";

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

fn upgrade(package: &str) -> Action {
    Action {
        version: Some("2".into()),
        architecture: Some("amd64".into()),
        purge: false,
        ..remove(package)
    }
}

#[tokio::test]
async fn integrated_desktop_absent() {
    let never = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(HELIUM.to_vec()) },
        |_| async { panic!("no component owner lookup expected") },
        || Ok(vec![]),
        |_, _| panic!("no component manifest expected"),
    )
    .await
    .unwrap();
    assert_eq!(never.health(Component::Desktop), Health::Absent);
    assert_eq!(never.profile.mark(Component::Desktop), Mark::Never);
    assert!(!never.profile.requires(Component::Desktop, "helium-bin"));
    check_plan(Some(&never), &[remove("helium-bin")], &["helium-bin"]).unwrap();

    let rollback = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(HELIUM.to_vec()) },
        |_| async { panic!("no component owner lookup expected") },
        || Ok(vec![Component::Desktop]),
        |_, _| panic!("no component manifest expected"),
    )
    .await
    .unwrap();
    assert_eq!(rollback.health(Component::Desktop), Health::Unknown);
    assert_eq!(rollback.profile.mark(Component::Desktop), Mark::Unconfirmed);
    assert!(!rollback.profile.requires(Component::Desktop, "helium-bin"));
    let error = check_plan(Some(&rollback), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
    assert_eq!(
        error,
        "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed"
    );
    check_plan(Some(&rollback), &[upgrade("yuos-desktop")], &[]).unwrap();
}

#[tokio::test]
async fn integrated_desktop_corrupt() {
    let marker = "private-source-text";
    for wrong_manifest in [false, true] {
        let observed = collect(
            || Ok((Profile::default(), Origin::New)),
            || async { Ok(DESKTOP_INSTALLED.to_vec()) },
            |path: std::path::PathBuf| {
                assert_eq!(
                    path,
                    std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
                );
                async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
            },
            || Ok(vec![]),
            |package: &str, owners: &[String]| {
                assert_eq!(package, "yuos-desktop");
                assert_eq!(owners, ["yuos-desktop:amd64"]);
                if wrong_manifest {
                    Ok(Some(Component::Core))
                } else {
                    Err(marker.to_string())
                }
            },
        )
        .await;
        let error = observed.unwrap_err();
        assert!(!error.contains(marker), "{error}");
        let reason = if wrong_manifest {
            "the manifest of yuos-desktop names another component"
        } else {
            "the manifest of yuos-desktop could not be verified"
        };
        assert!(error.contains(reason), "{error}");
        let error = check_plan(None, &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
        assert_eq!(
            error,
            "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed"
        );
        assert!(!error.contains(marker));
        check_plan(None, &[upgrade("yuos-desktop")], &[]).unwrap();
    }

    let damaged = collect(
        || Ok((Profile::unconfirmed(), Origin::Damaged)),
        || async { Ok(HELIUM.to_vec()) },
        |_| async { panic!("no component owner lookup expected") },
        || panic!("history is not read for a damaged record"),
        |_, _| panic!("no component manifest expected"),
    )
    .await
    .unwrap();
    assert_eq!(damaged.health(Component::Desktop), Health::Unknown);
    assert_eq!(damaged.profile.mark(Component::Desktop), Mark::Unconfirmed);
    let error = check_plan(Some(&damaged), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
    assert_eq!(
        error,
        "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed"
    );
    assert!(!error.contains(marker));
    check_plan(Some(&damaged), &[upgrade("yuos-desktop")], &[]).unwrap();
}

#[tokio::test]
async fn integrated_desktop_recovery() {
    let established = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(DESKTOP_INSTALLED.to_vec()) },
        |path: std::path::PathBuf| {
            assert_eq!(
                path,
                std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
            );
            async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
        },
        || Ok(vec![]),
        |package: &str, owners: &[String]| {
            assert_eq!(package, "yuos-desktop");
            assert_eq!(owners, ["yuos-desktop:amd64"]);
            Ok(Some(Component::Desktop))
        },
    )
    .await
    .unwrap();
    assert_eq!(established.health(Component::Desktop), Health::Ok);
    assert_eq!(established.profile.mark(Component::Desktop), Mark::Expected);
    assert!(
        established
            .profile
            .requires(Component::Desktop, "helium-bin")
    );
    let mut saved = Profile::decode(&established.profile.encode().unwrap()).unwrap();

    for round in 0..10 {
        let rows = if round % 2 == 0 {
            HELIUM
        } else {
            DESKTOP_RESIDUAL
        };
        let observed = collect(
            || Ok((saved.clone(), Origin::Ready)),
            || async { Ok(rows.to_vec()) },
            |_| async { panic!("no component owner lookup expected") },
            || panic!("history is not read for a ready record"),
            |_, _| panic!("no component manifest expected"),
        )
        .await
        .unwrap();
        assert_eq!(observed.health(Component::Desktop), Health::Missing);
        assert_eq!(observed.profile.mark(Component::Desktop), Mark::Expected);
        assert!(observed.profile.requires(Component::Desktop, "helium-bin"));
        let error =
            check_plan(Some(&observed), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
        assert_eq!(
            error,
            "PROTECTED_DEPENDENCY: helium-bin is needed by a Yu OS system component that is missing or damaged"
        );
        saved = Profile::decode(&observed.profile.encode().unwrap()).unwrap();
    }
    assert_eq!(saved.mark(Component::Desktop), Mark::Expected);
    assert!(saved.requires(Component::Desktop, "helium-bin"));

    for status in [
        "half-installed",
        "unpacked",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
    ] {
        let rows = format!(
            "helium-bin\t2\tamd64\tinstalled\t\t\t\t\nyuos-desktop\t1\tamd64\t{status}\thelium-bin\t\t\t\n"
        );
        let observed = collect(
            || Ok((saved.clone(), Origin::Ready)),
            || async { Ok(rows.as_bytes().to_vec()) },
            |path: std::path::PathBuf| {
                assert_eq!(
                    path,
                    std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
                );
                async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
            },
            || panic!("history is not read for a ready record"),
            |package: &str, owners: &[String]| {
                assert_eq!(package, "yuos-desktop");
                assert_eq!(owners, ["yuos-desktop:amd64"]);
                Ok(Some(Component::Desktop))
            },
        )
        .await
        .unwrap();
        assert_eq!(observed.health(Component::Desktop), Health::Damaged);
        assert_eq!(observed.profile.mark(Component::Desktop), Mark::Expected);
        assert!(observed.profile.requires(Component::Desktop, "helium-bin"));
        let error =
            check_plan(Some(&observed), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
        assert_eq!(
            error,
            "PROTECTED_DEPENDENCY: helium-bin is needed by a Yu OS system component that is missing or damaged"
        );
        check_plan(Some(&observed), &[upgrade("yuos-desktop")], &[]).unwrap();
    }
}

#[tokio::test]
async fn integrated_desktop_rediscovered() {
    let established = collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(DESKTOP_INSTALLED.to_vec()) },
        |path: std::path::PathBuf| {
            assert_eq!(
                path,
                std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop.json")
            );
            async { Ok(vec!["yuos-desktop:amd64".to_string()]) }
        },
        || Ok(vec![]),
        |package: &str, owners: &[String]| {
            assert_eq!(package, "yuos-desktop");
            assert_eq!(owners, ["yuos-desktop:amd64"]);
            Ok(Some(Component::Desktop))
        },
    )
    .await
    .unwrap();
    let mut saved = Profile::decode(&established.profile.encode().unwrap()).unwrap();
    saved.retire(Component::Desktop, &["config-files"]).unwrap();
    assert_eq!(saved.mark(Component::Desktop), Mark::Retired);
    assert!(!saved.requires(Component::Desktop, "helium-bin"));

    for _ in 0..10 {
        let observed = collect(
            || Ok((saved.clone(), Origin::Ready)),
            || async { Ok(DESKTOP_RESIDUAL.to_vec()) },
            |_| async { panic!("no component owner lookup expected") },
            || panic!("history is not read for a ready record"),
            |_, _| panic!("no component manifest expected"),
        )
        .await
        .unwrap();
        assert_eq!(observed.health(Component::Desktop), Health::Absent);
        assert_eq!(observed.profile.mark(Component::Desktop), Mark::Retired);
        assert!(!observed.profile.requires(Component::Desktop, "helium-bin"));
        assert!(observed.retired_residual("yuos-desktop", Some("amd64")));
        check_plan(
            Some(&observed),
            &[remove("yuos-desktop")],
            &["yuos-desktop:amd64"],
        )
        .unwrap();
        check_plan(Some(&observed), &[remove("helium-bin")], &["helium-bin"]).unwrap();
        saved = Profile::decode(&observed.profile.encode().unwrap()).unwrap();
    }
    assert_eq!(saved.mark(Component::Desktop), Mark::Retired);

    let observed = collect(
        || Ok((saved, Origin::Ready)),
        || async { Ok(OTHER_DESKTOP_INSTALLED.to_vec()) },
        |path: std::path::PathBuf| {
            assert_eq!(
                path,
                std::path::Path::new("/usr/lib/yuos/system-components.d/yuos-desktop-ubuntu.json")
            );
            async { Ok(vec!["yuos-desktop-ubuntu:amd64".to_string()]) }
        },
        || panic!("history is not read for a ready record"),
        |package: &str, owners: &[String]| {
            assert_eq!(package, "yuos-desktop-ubuntu");
            assert_eq!(owners, ["yuos-desktop-ubuntu:amd64"]);
            Ok(Some(Component::Desktop))
        },
    )
    .await
    .unwrap();
    assert_eq!(observed.health(Component::Desktop), Health::Ok);
    assert_eq!(observed.profile.mark(Component::Desktop), Mark::Expected);
    assert!(observed.profile.requires(Component::Desktop, "helium-bin"));
    let error = check_plan(
        Some(&observed),
        &[remove("yuos-desktop-ubuntu")],
        &["yuos-desktop-ubuntu"],
    )
    .unwrap_err();
    assert_eq!(
        error,
        "PROTECTED_DIRECT: yuos-desktop-ubuntu is part of Yu OS and cannot be removed"
    );
    let error = check_plan(
        Some(&observed),
        &[remove("helium-bin"), remove("yuos-desktop-ubuntu")],
        &["helium-bin", "yuos-desktop-ubuntu"],
    )
    .unwrap_err();
    assert_eq!(
        error,
        "PROTECTED_DIRECT: yuos-desktop-ubuntu is part of Yu OS and cannot be removed"
    );
    let error = check_plan(
        Some(&observed),
        &[remove("yuos-desktop-ubuntu")],
        &["helium-bin"],
    )
    .unwrap_err();
    assert_eq!(
        error,
        "PROTECTED_DEPENDENCY: this change would also remove yuos-desktop-ubuntu, which is part of Yu OS"
    );
}

include!("damaged.rs");
