use super::check_roots;
use super::super::Action;

fn removal(name: &str) -> Action {
    Action {
        package: name.into(),
        query: name.into(),
        old_version: Some("1.0".into()),
        old_architecture: Some("amd64".into()),
        version: None,
        architecture: None,
        purge: false,
    }
}

fn expect_denial(actions: &[Action], targets: &[&str], reason: &str, root: &str) {
    let error = check_roots(actions, targets).expect_err("protected removal");
    assert!(error.contains(reason) && error.contains(root), "{error}");
}

#[test]
fn g1_builtin_roots() {
    for name in [
        "yuos-core", "yuos-base", "yuos-desktop", "yuos-desktop-ubuntu",
        "yuos-app-activity-monitor", "yuos-app-browser", "yuos-app-capture",
        "yuos-app-settings", "yuos-app-files", "yuos-app-store", "yuos-app-launcher",
        "yuos-app-notifications", "yuos-apps-agent", "quickshell", "xwayland",
    ] {
        expect_denial(&[removal(name)], &[name], "PROTECTED_DIRECT", name);
    }
}

#[test]
fn g1_helium_cases() {
    let mut plan = vec![removal("fixture-editor"), removal("helium-bin")];
    check_roots(&plan, &["helium-bin", "fixture-editor"]).unwrap();
    plan.push(removal("yuos-desktop"));
    expect_denial(&plan, &["helium-bin", "fixture-editor"], "PROTECTED_DEPENDENCY", "yuos-desktop");
    expect_denial(&plan, &[], "PROTECTED_DEPENDENCY", "yuos-desktop");
}

#[test]
fn g1_purge_and_qualifier() {
    let mut action = removal("yuos-desktop");
    action.purge = true;
    action.old_version = None;
    action.old_architecture = None;
    action.query = "yuos-desktop:amd64".into();
    expect_denial(&[action], &["yuos-desktop:amd64"], "PROTECTED_DIRECT", "yuos-desktop");
    expect_denial(&[removal("yuos-base:amd64")], &[], "PROTECTED_DEPENDENCY", "yuos-base");
}

#[test]
fn g1_direct_precedes_dependent() {
    let mut plan = [removal("yuos-app-browser"), removal("yuos-desktop")];
    for _ in 0..2 {
        expect_denial(&plan, &["yuos-desktop"], "PROTECTED_DIRECT", "yuos-desktop");
        plan.reverse();
    }
}

#[test]
fn g1_no_removal_of_roots() {
    let mut upgrade = removal("yuos-desktop");
    upgrade.version = Some("2.0".into());
    upgrade.architecture = Some("amd64".into());
    check_roots(&[], &["yuos-desktop"]).unwrap();
    check_roots(&[upgrade.clone(), removal("yuos-desktop-tools")], &[]).unwrap();
    upgrade.version = upgrade.old_version.clone();
    check_roots(&[upgrade.clone()], &[]).unwrap();
    upgrade.old_version = None;
    upgrade.old_architecture = None;
    check_roots(&[upgrade], &[]).unwrap();
}
