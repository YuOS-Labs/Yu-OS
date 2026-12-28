use super::super::expectations::Profile;
use super::super::profile_store::Origin;
use super::super::reconcile::reconcile;
use super::{Component, Roots, built_in, component_of, roots};

fn row(name: &str, state: &str, depends: &str) -> String {
    format!("{name}\t1\tamd64\t{state}\t{depends}\t\t\t\n")
}

fn read(saved: &Profile, data: &str) -> Option<Roots> {
    let snapshot = reconcile(
        saved,
        Origin::Ready,
        data.as_bytes(),
        || panic!("not the first scan"),
        |name| Ok(component_of(name).ok()),
    )
    .unwrap();
    let before = snapshot.clone();
    let found = roots(&snapshot);
    assert_eq!(snapshot, before);
    found
}

fn headless() -> String {
    row("yuos-core", "installed", "") + &row("yuos-base", "installed", "")
}

/// A profile that saw the desktop installed with two direct dependencies.
fn with_desktop() -> Profile {
    let mut profile = Profile::default();
    profile
        .observe(
            Component::Desktop,
            &[("yuos-desktop", "installed", &["helium-bin", "example-runtime"])],
            false,
        )
        .unwrap();
    profile
}

fn ids(roots: &Roots) -> Vec<&str> {
    roots.components.iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn healthy_components_start_from_their_packages_and_keep_nothing_on_record() {
    let data = headless() + &row("yuos-desktop", "installed", "helium-bin");
    let found = read(&with_desktop(), &data).unwrap();
    assert_eq!(&ids(&found)[..3], ["core", "base", "desktop"]);
    assert_eq!(found.components[0].packages, ["yuos-core"]);
    assert_eq!(found.components[1].packages, ["yuos-base"]);
    assert_eq!(found.components[2].packages, ["yuos-desktop", "yuos-desktop-ubuntu"]);
    assert!(found.components.iter().all(|c| c.recorded.is_empty()));
    assert!(found.residual.is_empty());
}

#[test]
fn every_other_built_in_package_is_a_root_under_its_own_name() {
    let found = read(&Profile::default(), &headless()).unwrap();
    // No desktop was ever here, so it is no root.
    assert_eq!(&ids(&found)[..2], ["core", "base"]);
    let others = &found.components[2..];
    assert_eq!(others.len(), super::BUILT_IN.len() - 4);
    for other in others {
        assert!(built_in(&other.id) && component_of(&other.id).is_err());
        assert_eq!(other.packages, [other.id.clone()]);
        assert!(other.recorded.is_empty());
    }
    assert!(others.iter().any(|other| other.id == "yuos-app-browser"));
}

#[test]
fn a_missing_or_damaged_component_keeps_what_is_on_record() {
    let wanted = ["example-runtime", "helium-bin"];
    let missing = read(&with_desktop(), &headless()).unwrap();
    assert_eq!(missing.components[2].id, "desktop");
    assert_eq!(missing.components[2].recorded, wanted);

    let data = headless() + &row("yuos-desktop", "half-configured", "");
    let damaged = read(&with_desktop(), &data).unwrap();
    assert_eq!(damaged.components[2].id, "desktop");
    assert_eq!(damaged.components[2].recorded, wanted);
}

#[test]
fn an_unknown_component_gives_no_roots() {
    // Leftover configuration that no record explains.
    let data = headless() + &row("yuos-desktop", "config-files", "");
    assert_eq!(read(&Profile::default(), &data), None);
}

#[test]
fn a_retired_component_is_no_root_and_its_leftover_is_named() {
    let mut saved = with_desktop();
    saved.retire(Component::Desktop, &["config-files"]).unwrap();
    let data = headless() + &row("yuos-desktop", "config-files", "");
    let found = read(&saved, &data).unwrap();
    assert!(!ids(&found).contains(&"desktop"));
    assert_eq!(found.residual, ["yuos-desktop"]);
}

#[test]
fn built_in_ignores_the_architecture_suffix() {
    assert!(built_in("yuos-app-browser") && built_in("yuos-desktop:amd64"));
    assert!(!built_in("helium-bin") && !built_in("yuos-app-example"));
}
