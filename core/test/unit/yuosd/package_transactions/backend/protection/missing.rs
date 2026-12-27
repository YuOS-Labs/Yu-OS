use super::{Component, Health, Profile, Snapshot};
fn snapshot(desktop: Health) -> Snapshot {
    let mut profile = Profile::default();
    profile
        .observe(
            Component::Desktop,
            &[(
                "yuos-desktop",
                "installed",
                &["helium-bin", "example-runtime"],
            )],
            false,
        )
        .unwrap();
    let mut snapshot = super::reconcile(
        &profile,
        super::Origin::Ready,
        b"editor\t1\tamd64\tinstalled\t\t\t\t\n",
        || panic!(),
        |_| panic!(),
    )
    .unwrap();
    snapshot.core = Health::Ok;
    snapshot.base = Health::Ok;
    snapshot.desktop = desktop;
    snapshot
}

#[test]
fn missing_known_dependencies() {
    for health in [Health::Damaged, Health::Missing] {
        let s = snapshot(health);
        s.check_removals(&["other", "helium-bin-helper"]).unwrap();
        let e = s
            .check_removals(&["other", "helium-bin:amd64"])
            .unwrap_err();
        assert!(e.starts_with("PROTECTED_DEPENDENCY:") && e.contains("helium-bin"));
        let err = s
            .check_removals(&["helium-bin", "example-runtime:arm64"])
            .unwrap_err();
        assert!(err.contains("example-runtime") && !err.contains(":arm64"));
        assert_eq!(
            err,
            s.check_removals(&["example-runtime", "helium-bin"])
                .unwrap_err()
        );
    }
    let mut s = snapshot(Health::Ok);
    s.base = Health::Missing;
    s.profile
        .observe(
            Component::Base,
            &[("yuos-base", "installed", &["base-need"])],
            false,
        )
        .unwrap();
    assert!(
        s.check_removals(&["base-need"])
            .unwrap_err()
            .starts_with("PROTECTED_DEPENDENCY:")
    );
}

#[test]
fn missing_unknown_state() {
    for i in 0..3 {
        let mut s = snapshot(Health::Missing);
        match i {
            0 => s.core = Health::Unknown,
            1 => s.base = Health::Unknown,
            _ => s.desktop = Health::Unknown,
        }
        s.check_removals(&[]).unwrap();
        let e = s.check_removals(&["private-app"]).unwrap_err();
        assert!(e.starts_with("PROTECTION_UNKNOWN:") && !e.contains("private-app"));
        assert_eq!(e, s.check_removals(&["helium-bin"]).unwrap_err());
    }
}

#[test]
fn missing_healthy_and_retired() {
    let mut s = snapshot(Health::Ok);
    s.check_removals(&["helium-bin"]).unwrap();
    s.profile.retire(Component::Desktop, &[]).unwrap();
    s.desktop = Health::Absent;
    s.check_removals(&["helium-bin"]).unwrap();
    s.profile = Profile::default();
    s.check_removals(&["example-runtime"]).unwrap();
}
