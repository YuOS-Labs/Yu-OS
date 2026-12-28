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

use super::super::super::Operation;

/// Every variant of `Operation` that APT dispatches. `Restore` counts twice: back to the
/// previous version is an installation, back to "not installed" a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AptVariant {
    Install,
    InstallPackages,
    EnsurePackages,
    RemovePackages,
    PurgePackages,
    UpgradePackages,
    InstallVersion,
    InstallRelease,
    Remove,
    Purge,
    Upgrade,
    UpgradeAll,
    RestoreVersion,
    RestoreUninstalled,
}

impl AptVariant {
    const ALL: [Self; 14] = [
        Self::Install,
        Self::InstallPackages,
        Self::EnsurePackages,
        Self::RemovePackages,
        Self::PurgePackages,
        Self::UpgradePackages,
        Self::InstallVersion,
        Self::InstallRelease,
        Self::Remove,
        Self::Purge,
        Self::Upgrade,
        Self::UpgradeAll,
        Self::RestoreVersion,
        Self::RestoreUninstalled,
    ];

    /// The variant of `operation`, or `None` for the one APT never dispatches.
    ///
    /// There is no wildcard arm: a variant added to `Operation` does not compile until it
    /// is classified here, and the test below runs every variant this returns.
    fn of(operation: &Operation) -> Option<Self> {
        match operation {
            Operation::Install { .. } => Some(Self::Install),
            Operation::InstallPackages { .. } => Some(Self::InstallPackages),
            Operation::EnsurePackages { .. } => Some(Self::EnsurePackages),
            Operation::RemovePackages { .. } => Some(Self::RemovePackages),
            Operation::PurgePackages { .. } => Some(Self::PurgePackages),
            Operation::UpgradePackages { .. } => Some(Self::UpgradePackages),
            Operation::InstallVersion { .. } => Some(Self::InstallVersion),
            Operation::InstallRelease { .. } => Some(Self::InstallRelease),
            Operation::Flatpak { .. } => None,
            Operation::Remove { .. } => Some(Self::Remove),
            Operation::Purge { .. } => Some(Self::Purge),
            Operation::Upgrade { .. } => Some(Self::Upgrade),
            Operation::UpgradeAll => Some(Self::UpgradeAll),
            Operation::Restore {
                previous_version: None,
                ..
            } => Some(Self::RestoreUninstalled),
            Operation::Restore {
                previous_version: Some(_),
                ..
            } => Some(Self::RestoreVersion),
        }
    }

    /// Whether the operation itself asks APT to remove the packages it names.
    fn removes(self) -> bool {
        match self {
            Self::Remove
            | Self::RemovePackages
            | Self::Purge
            | Self::PurgePackages
            | Self::RestoreUninstalled => true,
            Self::Install
            | Self::InstallPackages
            | Self::EnsurePackages
            | Self::UpgradePackages
            | Self::InstallVersion
            | Self::InstallRelease
            | Self::Upgrade
            | Self::UpgradeAll
            | Self::RestoreVersion => false,
        }
    }

    /// The names this test puts into the operation of this variant, decided by the verb
    /// alone and never by asking the operation built from them: a single-package verb
    /// names only the first of `names`, a batch names all of them and `UpgradeAll` names
    /// none. The expectations below are made from these, so that the production accessors
    /// are held to them instead of being asked what to expect.
    fn carries<'a>(self, names: &'a [&'a str]) -> &'a [&'a str] {
        match self {
            Self::InstallPackages
            | Self::EnsurePackages
            | Self::RemovePackages
            | Self::PurgePackages
            | Self::UpgradePackages => names,
            Self::Install
            | Self::InstallVersion
            | Self::InstallRelease
            | Self::Remove
            | Self::Purge
            | Self::Upgrade
            | Self::RestoreVersion
            | Self::RestoreUninstalled => &names[..1],
            Self::UpgradeAll => &[],
        }
    }

    /// The operation of this variant, built from exactly the names `carries` returns.
    fn operation(self, names: &[&str]) -> Operation {
        let names = self.carries(names);
        let single = || names[0].to_string();
        let batch = || names.iter().map(|name| name.to_string()).collect();
        let version = || "1:2.3-1".to_string();
        match self {
            Self::Install => Operation::Install { package: single() },
            Self::InstallPackages => Operation::InstallPackages { packages: batch() },
            Self::EnsurePackages => Operation::EnsurePackages { packages: batch() },
            Self::RemovePackages => Operation::RemovePackages { packages: batch() },
            Self::PurgePackages => Operation::PurgePackages { packages: batch() },
            Self::UpgradePackages => Operation::UpgradePackages { packages: batch() },
            Self::InstallVersion => Operation::InstallVersion {
                package: single(),
                version: version(),
            },
            Self::InstallRelease => Operation::InstallRelease {
                package: single(),
                version: version(),
            },
            Self::Remove => Operation::Remove { package: single() },
            Self::Purge => Operation::Purge { package: single() },
            Self::Upgrade => Operation::Upgrade { package: single() },
            Self::UpgradeAll => Operation::UpgradeAll,
            Self::RestoreVersion | Self::RestoreUninstalled => Operation::Restore {
                package: single(),
                previous_version: (self == Self::RestoreVersion).then(version),
                was_held: false,
                mutation_session: "fixture".into(),
                mutation_seq: 1,
            },
        }
    }
}

/// A machine that never had a desktop: no component is unknown, so the reason comes from
/// the built-in packages alone, whatever the verb asked for.
async fn desktop_never_installed() -> super::super::reconcile::Snapshot {
    collect(
        || Ok((Profile::default(), Origin::New)),
        || async { Ok(HELIUM.to_vec()) },
        |_| async { panic!("no component owner lookup expected") },
        || Ok(vec![]),
        |_, _| panic!("no component manifest expected"),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn coverage_every_verb_reaches_the_judgement() {
    use super::super::super::{removal_targets, simulation};
    use super::super::check_with;

    // No line carries an old version in brackets: such a line makes `simulation` ask
    // the real dpkg, so it cannot be part of synthetic output.
    const REMOVES_DESKTOP: &str = "Reading package lists... Done\nBuilding dependency tree... Done\nThe following packages will be REMOVED:\n  helium-bin yuos-desktop\n0 upgraded, 0 newly installed, 2 to remove and 0 not upgraded.\nRemv helium-bin\nRemv yuos-desktop\n";
    const INSTALLS_ONLY: &str = "Reading package lists... Done\nBuilding dependency tree... Done\nThe following NEW packages will be installed:\n  helium-bin\n0 upgraded, 1 newly installed, 0 to remove and 0 not upgraded.\nInst helium-bin (2 [amd64])\n";
    const DIRECT: &str = "PROTECTED_DIRECT: yuos-desktop is part of Yu OS and cannot be removed";
    const DEPENDENCY: &str =
        "PROTECTED_DEPENDENCY: this change would also remove yuos-desktop, which is part of Yu OS";

    let never = desktop_never_installed().await;
    assert_eq!(never.health(Component::Desktop), Health::Absent);
    let removals = simulation(REMOVES_DESKTOP, false).await.unwrap();
    assert_eq!(
        removals
            .iter()
            .map(|action| action.package.as_str())
            .collect::<Vec<_>>(),
        ["helium-bin", "yuos-desktop"]
    );
    let installs = simulation(INSTALLS_ONLY, false).await.unwrap();
    assert_eq!(installs.len(), 1);
    assert!(installs.iter().all(|action| action.version.is_some()));

    for variant in AptVariant::ALL {
        for names in [
            &["yuos-desktop"][..],
            &["helium-bin"][..],
            &["helium-bin", "yuos-desktop"][..],
            &["helium-bin", "fixture-editor"][..],
        ] {
            let case = format!("{variant:?} {names:?}");
            // What this test puts into the operation, by the verb alone: a batch every
            // name, a single-package verb only `names[0]`. Only those can be its removal
            // targets, and a verb that does not remove has none.
            let named = variant.carries(names);
            let operation = variant.operation(names);
            assert_eq!(AptVariant::of(&operation), Some(variant), "{case}");
            let targets = removal_targets(&operation);
            let expected_targets: &[&str] = if variant.removes() { named } else { &[] };
            assert_eq!(targets, expected_targets, "{case}");

            // As `prepare` does it: the parsed plan with the targets of this operation.
            let purge = matches!(variant, AptVariant::Purge | AptVariant::PurgePackages);
            let actions = simulation(REMOVES_DESKTOP, purge).await.unwrap();
            let error = check_with(&actions, &targets, || async { Ok(never.clone()) })
                .await
                .unwrap_err();
            // The reason follows from the verb and the names this test gave it, not from
            // what the production code reports about the operation.
            let expected = if variant.removes() && named.contains(&"yuos-desktop") {
                DIRECT
            } else {
                DEPENDENCY
            };
            assert_eq!(error, expected, "{case}");

            // A plan that only installs passes for every verb, and reads nothing.
            let reads = std::cell::Cell::new(0);
            check_with(&installs, &targets, || {
                reads.set(reads.get() + 1);
                async { Ok(never.clone()) }
            })
            .await
            .unwrap();
            assert_eq!(reads.get(), 0, "{case}");
        }
    }
}

#[test]
fn coverage_environment_changes_nothing() {
    use super::super::check_roots;
    use crate::test_env::{TestEnvVarGuard, lock_env};

    fn refused(result: &Result<(), String>) -> &str {
        result.as_ref().expect_err("the desktop must be refused")
    }

    let _lock = lock_env();
    let helium = || check_roots(&[remove("helium-bin")], &["helium-bin"]);
    let desktop = || check_roots(&[remove("yuos-desktop")], &["yuos-desktop"]);
    let along = || {
        check_roots(
            &[remove("helium-bin"), remove("yuos-desktop")],
            &["helium-bin"],
        )
    };
    // Written here, not taken from what `check_roots` answers: helium-bin is not protected
    // by itself, the desktop is refused by name, and so is a change that would take the
    // desktop along.
    const DIRECT: &str = "PROTECTED_DIRECT: yuos-desktop is part of Yu OS and cannot be removed";
    const DEPENDENCY: &str =
        "PROTECTED_DEPENDENCY: this change would also remove yuos-desktop, which is part of Yu OS";
    let expected = [Ok(()), Err(DIRECT.to_string()), Err(DEPENDENCY.to_string())];
    assert_eq!([helium(), desktop(), along()], expected);

    {
        let _protected = TestEnvVarGuard::set("YUOS_PROTECTED_PACKAGES", "helium-bin");
        let _unprotected = TestEnvVarGuard::set("YUOS_UNPROTECTED_PACKAGES", "yuos-desktop");
        let _components = TestEnvVarGuard::set("YUOS_SYSTEM_COMPONENTS", "helium-bin");
        let _force = TestEnvVarGuard::set("YUOS_PACKAGE_FORCE_REMOVE", "yuos-desktop");
        let _allow = TestEnvVarGuard::set("YUOS_ALLOW_PROTECTED_REMOVAL", "");
        let with_variables = [helium(), desktop(), along()];
        // The refusal of the desktop names the desktop, never the protected variable's
        // package.
        assert!(!refused(&with_variables[1]).contains("helium-bin"));
        assert_eq!(with_variables, expected);
    }
    assert_eq!([helium(), desktop(), along()], expected);
}

/// A real `Store` in a temporary directory, as `store_lost_record` makes one.
fn temp_store(root: &std::path::Path) -> super::super::profile_store::Store {
    use std::os::unix::fs::MetadataExt;

    super::super::profile_store::Store::at(
        root.join("lifecycle"),
        std::fs::metadata(root).unwrap().uid(),
    )
}

/// dpkg rows with Core and Base always installed. A lost record leaves a component
/// dpkg has no provider for unknown, which refuses every removal before the desktop
/// is looked at.
const DESKTOP_NEEDS_HELIUM: &[u8] = b"yuos-core\t1\tamd64\tinstalled\t\t\t\t\nyuos-base\t1\tamd64\tinstalled\t\t\t\t\nhelium-bin\t2\tamd64\tinstalled\t\t\t\t\nyuos-desktop\t1\tamd64\tinstalled\thelium-bin\t\t\t\n";
const DESKTOP_GONE: &[u8] = b"yuos-core\t1\tamd64\tinstalled\t\t\t\t\nyuos-base\t1\tamd64\tinstalled\t\t\t\t\nhelium-bin\t2\tamd64\tinstalled\t\t\t\t\n";
const DESKTOP_CONFIG_ONLY: &[u8] = b"yuos-core\t1\tamd64\tinstalled\t\t\t\t\nyuos-base\t1\tamd64\tinstalled\t\t\t\t\nyuos-desktop\t1\tamd64\tconfig-files\t\t\t\t\n";

/// The three inventories of AL-010 and AL-035: the desktop is installed, gone, or only
/// its configuration is left.
const LOST_RECORD_INVENTORIES: [&[u8]; 3] =
    [DESKTOP_NEEDS_HELIUM, DESKTOP_GONE, DESKTOP_CONFIG_ONLY];

/// Every provider is owned by the package it names, as `query_package_owners` reports
/// for an installed system package.
fn owned(
    path: std::path::PathBuf,
) -> impl std::future::Future<Output = Result<Vec<String>, String>> {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap()
        .to_string();
    assert_eq!(
        path,
        std::path::Path::new(super::MANIFESTS).join(format!("{name}.json"))
    );
    async move { Ok(vec![format!("{name}:amd64")]) }
}

/// The manifest of each provider names the component it provides.
fn own_component(package: &str, owners: &[String]) -> Result<Option<Component>, String> {
    assert_eq!(owners, [format!("{package}:amd64")]);
    Ok(Some(match package {
        "yuos-core" => Component::Core,
        "yuos-base" => Component::Base,
        "yuos-desktop" => Component::Desktop,
        other => panic!("unexpected provider {other}"),
    }))
}

/// What `collect` observes from the record `store` loads and the dpkg `rows`.
async fn observe(
    store: &super::super::profile_store::Store,
    rows: &[u8],
) -> Result<super::super::reconcile::Snapshot, String> {
    collect(
        || store.load(),
        || async { Ok(rows.to_vec()) },
        owned,
        || Ok(vec![]),
        own_component,
    )
    .await
}

/// The same observation, which these inventories and readers always produce.
async fn observed(
    store: &super::super::profile_store::Store,
    rows: &[u8],
) -> super::super::reconcile::Snapshot {
    observe(store, rows).await.unwrap()
}

/// A real store whose initialized record was saved and then lost or truncated, as a
/// crash or a damaged disk leaves it. Nothing reads the record after the damage: the first
/// read is the test's. The temporary directory lives as long as the store.
fn damaged_record(damage: &str) -> (tempfile::TempDir, super::super::profile_store::Store) {
    let tmp = tempfile::tempdir().unwrap();
    let store = temp_store(tmp.path());
    let mut expected = Profile::default();
    expected
        .observe(
            Component::Desktop,
            &[("yuos-desktop", "installed", &["helium-bin"])],
            false,
        )
        .unwrap();
    store.save(&expected).unwrap();
    let file = tmp.path().join("lifecycle/profile.json");
    if damage == "removed" {
        std::fs::remove_file(&file).unwrap();
    } else {
        std::fs::write(&file, b"{truncated").unwrap();
    }
    (tmp, store)
}

/// The first read of the record `damaged_record` left reports it as damaged and nothing
/// else, whatever is on disk.
fn assert_damaged(store: &super::super::profile_store::Store, damage: &str) {
    let (loaded, origin) = store.load().unwrap();
    assert_eq!(origin, Origin::Damaged, "{damage}");
    assert_eq!(loaded, Profile::unconfirmed(), "{damage}");
}

#[tokio::test]
async fn coverage_lost_record_keeps_protection() {
    for damage in ["removed", "truncated"] {
        let (_tmp, store) = damaged_record(damage);
        assert_damaged(&store, damage);

        // The desktop is installed and needs helium-bin.
        let installed = observed(&store, DESKTOP_NEEDS_HELIUM).await;
        assert_eq!(installed.health(Component::Desktop), Health::Ok, "{damage}");
        assert_eq!(
            installed.profile.mark(Component::Desktop),
            Mark::Expected,
            "{damage}"
        );
        assert!(
            installed.profile.requires(Component::Desktop, "helium-bin"),
            "{damage}"
        );
        let error = check_plan(
            Some(&installed),
            &[remove("helium-bin"), remove("yuos-desktop")],
            &["helium-bin"],
        )
        .unwrap_err();
        assert_eq!(
            error,
            "PROTECTED_DEPENDENCY: this change would also remove yuos-desktop, which is part of Yu OS",
            "{damage}"
        );

        // Only helium-bin is left: nobody knows whether the desktop should be there.
        let gone = observed(&store, DESKTOP_GONE).await;
        assert_eq!(gone.health(Component::Desktop), Health::Unknown, "{damage}");
        let error = check_plan(Some(&gone), &[remove("helium-bin")], &["helium-bin"]).unwrap_err();
        assert_eq!(
            error,
            "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed",
            "{damage}"
        );
        assert!(!error.contains("helium-bin"), "{damage}");

        // Only the desktop's configuration is left: refused until an administrator
        // retires the component, allowed after it.
        let residual = observed(&store, DESKTOP_CONFIG_ONLY).await;
        assert!(
            check_plan(Some(&residual), &[remove("helium-bin")], &["helium-bin"]).is_err(),
            "{damage}"
        );
        super::retire_with(
            Component::Desktop,
            || observe(&store, DESKTOP_CONFIG_ONLY),
            |profile| store.save(profile),
        )
        .await
        .unwrap();
        let (saved, origin) = store.load().unwrap();
        assert_eq!(origin, Origin::Ready, "{damage}");
        assert_eq!(saved.mark(Component::Desktop), Mark::Retired, "{damage}");
        let retired = observed(&store, DESKTOP_CONFIG_ONLY).await;
        assert_eq!(
            retired.health(Component::Desktop),
            Health::Absent,
            "{damage}"
        );
        check_plan(Some(&retired), &[remove("helium-bin")], &["helium-bin"]).unwrap();
    }
}

type Entry = (
    std::path::PathBuf,
    &'static str,
    u32,
    std::time::SystemTime,
    Vec<u8>,
);

/// Every entry under `root`, relative to it, with its type, permission bits,
/// modification time and bytes.
fn tree(root: &std::path::Path) -> Vec<Entry> {
    use std::os::unix::fs::PermissionsExt;
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<Entry>) {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        for path in paths {
            let metadata = std::fs::symlink_metadata(&path).unwrap();
            let kind = if metadata.file_type().is_symlink() {
                "symlink"
            } else if metadata.is_dir() {
                "dir"
            } else if metadata.is_file() {
                "file"
            } else {
                "other"
            };
            let bytes = if kind == "file" {
                std::fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            out.push((
                path.strip_prefix(root).unwrap().to_path_buf(),
                kind,
                metadata.permissions().mode(),
                metadata.modified().unwrap(),
                bytes,
            ));
            if kind == "dir" {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

#[tokio::test]
async fn coverage_judgement_writes_nothing() {
    use super::super::check_with;

    const UNKNOWN: &str = "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed";
    for damage in ["removed", "truncated"] {
        let (tmp, store) = damaged_record(damage);
        // After the damage and before anything reads the record, so that a write on the
        // first read is a change against this baseline.
        let before = tree(tmp.path());
        let names: Vec<_> = before
            .iter()
            .map(|entry| entry.0.display().to_string())
            .collect();
        assert_eq!(
            names,
            if damage == "removed" {
                vec!["lifecycle", "lifecycle/initialized"]
            } else {
                vec![
                    "lifecycle",
                    "lifecycle/initialized",
                    "lifecycle/profile.json",
                ]
            },
            "{damage}"
        );
        if damage == "truncated" {
            assert_eq!(
                std::fs::read(tmp.path().join("lifecycle/profile.json")).unwrap(),
                b"{truncated",
                "{damage}: the baseline must still be the damaged record"
            );
        }
        // The first read, inside the compared range: it reports the record as damaged.
        assert_damaged(&store, damage);
        let both = [remove("helium-bin"), remove("yuos-desktop")];
        for (inventory, rows) in LOST_RECORD_INVENTORIES.into_iter().enumerate() {
            let snapshot = observe(&store, rows).await.unwrap();
            for (actions, targets) in [
                (&both[..], &["helium-bin"][..]),
                (&both[..], &["helium-bin", "yuos-desktop"][..]),
                (&both[..1], &["helium-bin"][..]),
            ] {
                // What each of these answers is `coverage_lost_record_keeps_protection`'s
                // to check; here only the directory matters.
                let _ = check_plan(Some(&snapshot), actions, targets);
                // The entry `prepare` calls, which makes its own observation inside.
                let _ = check_with(actions, targets, || observe(&store, rows)).await;
            }
            // A failed observation is judged too, and writes nothing either.
            let error = check_plan(None, &both[..1], &["helium-bin"]).unwrap_err();
            assert_eq!(error, UNKNOWN, "{damage}");
            assert_eq!(tree(tmp.path()), before, "{damage}, inventory {inventory}");
        }
    }
}
