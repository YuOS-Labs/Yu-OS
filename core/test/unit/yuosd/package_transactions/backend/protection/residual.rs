use super::super::profile_store::Origin;
use super::{Component, Health, Mark, Profile, Snapshot, reconcile};

const PROVIDERS: [(&str, Component); 4] = [
    ("yuos-core", Component::Core),
    ("yuos-base", Component::Base),
    ("yuos-desktop", Component::Desktop),
    ("yuos-desktop-ubuntu", Component::Desktop),
];

fn row(name: &str, state: &str) -> String {
    format!("{name}:amd64\t1\tamd64\t{state}\t\t\t\tsame\n")
}

fn read(saved: &Profile, data: &str) -> Snapshot {
    reconcile(
        saved,
        Origin::Ready,
        data.as_bytes(),
        || panic!("not the first scan"),
        |name| Ok(PROVIDERS.iter().find(|p| p.0 == name).map(|p| p.1)),
    )
    .unwrap()
}

fn retired(component: Component) -> Profile {
    let mut profile = Profile::default();
    profile.retire(component, &["config-files"]).unwrap();
    profile
}

#[test]
fn residual_exact_provider_and_architecture() {
    for (name, component) in PROVIDERS {
        let saved = retired(component);
        let snap = read(&saved, &row(name, "config-files"));
        let before = snap.clone();
        assert!(snap.retired_residual(name, None));
        assert!(snap.retired_residual(name, Some("amd64")));
        for arch in ["", "arm64", "any", "native"] {
            assert!(!snap.retired_residual(name, Some(arch)));
        }
        for other in ["", "helium-bin", "yuos-app-browser", "yuos-desktop:amd64"] {
            assert!(!snap.retired_residual(other, None));
        }
        for (other, _) in PROVIDERS {
            assert_eq!(snap.retired_residual(other, None), name == other);
        }
        assert_eq!(snap, before);
    }
}

#[test]
fn residual_needs_positive_evidence() {
    let name = "yuos-desktop";
    let saved = retired(Component::Desktop);
    for data in [
        row(name, "not-installed"),
        row("yuos-base", "installed"),
        row("yuos-desktop-ubuntu", "config-files"),
    ] {
        assert!(!read(&saved, &data).retired_residual(name, None));
    }
    let data = row(name, "config-files");
    let unknown = read(&Profile::default(), &data);
    assert_eq!(unknown.health(Component::Desktop), Health::Unknown);
    assert!(!unknown.retired_residual(name, None));
    let live = read(&saved, &row(name, "installed"));
    let missing = read(&live.profile, &data);
    assert_eq!(missing.health(Component::Desktop), Health::Missing);
    assert!(!missing.retired_residual(name, None));
    let mut pending = saved;
    pending
        .begin("0123456789abcdef0123456789abcdef", name, &["helium-bin"])
        .unwrap();
    assert!(!read(&pending, &data).retired_residual(name, None));
}

#[test]
fn residual_reinstall_either_provider() {
    let saved = retired(Component::Desktop);
    for state in [
        "installed",
        "half-installed",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
        "unpacked",
    ] {
        let live = row("yuos-desktop-ubuntu", state);
        let old = row("yuos-desktop", "config-files");
        for data in [live.clone(), format!("{live}{old}"), format!("{old}{live}")] {
            let snap = read(&saved, &data);
            assert_eq!(snap.profile.mark(Component::Desktop), Mark::Expected);
            assert!(!snap.retired_residual("yuos-desktop", None));
            assert!(!snap.retired_residual("yuos-desktop-ubuntu", None));
        }
    }
}

#[test]
fn residual_restart_keeps_retirement() {
    let name = "yuos-desktop-ubuntu";
    let mut saved = retired(Component::Desktop);
    for _ in 0..10 {
        let snap = read(&saved, &row(name, "config-files"));
        assert_eq!(snap.health(Component::Desktop), Health::Absent);
        assert_eq!(snap.profile.mark(Component::Desktop), Mark::Retired);
        assert!(snap.retired_residual(name, Some("amd64")));
        saved = snap.profile;
    }
}
