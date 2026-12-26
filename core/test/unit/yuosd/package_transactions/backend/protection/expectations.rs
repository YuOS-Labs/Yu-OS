use super::super::manifest::Component::{Base, Core, Desktop};
use super::super::profile::Mark::{Expected, Never, Retired, Unconfirmed};
use super::Profile;

const TX: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "0123456789abcdef0123456789abcdee";
const DEB: &str = "yuos-desktop";
const UBUNTU: &str = "yuos-desktop-ubuntu";

fn reload(value: &Profile) -> Profile {
    Profile::decode(&value.encode().unwrap()).unwrap()
}

#[test]
fn batch_keeps_one_original_for_two_desktop_providers() {
    let mut p = Profile::default();
    p.observe(Desktop, &[(DEB, "installed", &["old-runtime"])], false)
        .unwrap();
    let original = p.clone();
    p.begin_batch(
        TX,
        &[
            ("yuos-core", &["liba"]),
            (UBUNTU, &["new-runtime"]),
            (DEB, &["helium-bin"]),
        ],
    )
    .unwrap();
    p = reload(&p);
    assert_eq!(p.mark(Core), Expected);
    for dep in ["old-runtime", "new-runtime", "helium-bin"] {
        assert!(p.requires(Desktop, dep));
    }
    p.finish_batch(TX, true).unwrap();
    assert_eq!(reload(&p), original);
    assert!(p.finish_batch(TX, true).is_err());
}

#[test]
fn batch_rejects_bad_tail_without_partial_change() {
    let mut p = Profile::default();
    for rows in [
        vec![],
        vec![(DEB, &["good"][..]), ("unknown", &[][..])],
        vec![(DEB, &[][..]), (DEB, &[][..])],
        vec![("yuos-base", &[][..]), (DEB, &["bad/name"][..])],
    ] {
        assert!(p.begin_batch(TX, &rows).is_err());
        assert_eq!(p, Profile::default());
    }
    assert!(p.begin_batch("bad", &[(DEB, &[])]).is_err());
    assert_eq!(p, Profile::default());
}

#[test]
fn batch_isolates_pending_requests() {
    let mut p = Profile::default();
    p.begin(TX, DEB, &["helium-bin"]).unwrap();
    let original = reload(&p);
    assert!(p.begin_batch(TX, &[("yuos-core", &[])]).is_err());
    assert!(
        p.begin_batch(OTHER, &[("yuos-base", &[]), (UBUNTU, &[])])
            .is_err()
    );
    assert!(p.finish_batch(OTHER, true).is_err());
    assert_eq!(p, original);
    p.begin_batch(OTHER, &[("yuos-base", &["dep"])]).unwrap();
    p.finish_batch(OTHER, true).unwrap();
    assert_eq!(p, original);
    p.finish_batch(TX, false).unwrap();
    assert!(reload(&p).requires(Desktop, "helium-bin"));
    assert!(p.retire(Desktop, &[]).is_ok());
}

#[test]
fn batch_uncertain_outcome_preserves_dependencies() {
    let mut p = Profile::default();
    p.begin_batch(TX, &[(DEB, &["helium-bin"]), ("yuos-base", &["libc6"])])
        .unwrap();
    p = reload(&p);
    p.finish_batch(TX, false).unwrap();
    let p = reload(&p);
    assert!(p.requires(Desktop, "helium-bin"));
    assert!(p.requires(Base, "libc6"));
    let mut q = p.clone();
    let deps = (0..513).map(|i| format!("dep-{i}")).collect::<Vec<_>>();
    let refs = deps.iter().map(String::as_str).collect::<Vec<_>>();
    assert!(
        q.begin_batch(OTHER, &[("yuos-core", &[]), (DEB, &refs)])
            .is_err()
    );
    assert_eq!(p, q);
}

#[test]
fn expectations_first_scan_and_loss() {
    let mut profile = Profile::default();
    assert_eq!(profile.mark(Desktop), Never);
    profile.observe(Desktop, &[], true).unwrap();
    assert_eq!(reload(&profile).mark(Desktop), Unconfirmed);
    assert_eq!(profile.mark(Core), Never);
    let mut damaged = Profile::unconfirmed();
    for component in [Core, Base, Desktop] {
        assert_eq!(reload(&damaged).mark(component), Unconfirmed);
    }
    damaged
        .observe(Desktop, &[(UBUNTU, "unpacked", &["helium-bin"])], false)
        .unwrap();
    assert_eq!(reload(&damaged).mark(Desktop), Expected);
    assert_eq!(damaged.mark(Base), Unconfirmed);
}

#[test]
fn expectations_missing_keeps_evidence() {
    let mut p = Profile::default();
    p.observe(
        Desktop,
        &[(DEB, "installed", &["helium-bin", "eog"])],
        false,
    )
    .unwrap();
    for _ in 0..10 {
        p = reload(&p);
        p.observe(Desktop, &[], false).unwrap();
        assert_eq!(p.mark(Desktop), Expected);
        assert!(p.requires(Desktop, "helium-bin"));
        assert!(p.requires(Desktop, "eog"));
        assert!(!p.requires(Desktop, "helium"));
    }
    p.observe(Desktop, &[(UBUNTU, "installed", &["new-runtime"])], false)
        .unwrap();
    assert!(p.requires(Desktop, "new-runtime"));
    assert!(!p.requires(Desktop, "helium-bin"));
}

#[test]
fn expectations_retirement_and_reinstall() {
    let mut p = Profile::default();
    p.observe(Desktop, &[(DEB, "config-files", &[])], false)
        .unwrap();
    assert_eq!(p.mark(Desktop), Unconfirmed);
    for state in [
        "installed",
        "half-installed",
        "unpacked",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
        "unknown",
    ] {
        assert!(p.retire(Desktop, &[state]).is_err());
    }
    p.retire(Desktop, &["config-files"]).unwrap();
    for _ in 0..10 {
        p = reload(&p);
        p.observe(Desktop, &[(DEB, "config-files", &[])], false)
            .unwrap();
        assert_eq!(p.mark(Desktop), Retired);
    }
    p.observe(
        Desktop,
        &[(UBUNTU, "half-installed", &["helium-bin"])],
        false,
    )
    .unwrap();
    assert_eq!(p.mark(Desktop), Expected);
    assert!(p.requires(Desktop, "helium-bin"));
}

#[test]
fn expectations_pending_install_is_bound_to_attempt() {
    let mut p = Profile::default();
    p.observe(Desktop, &[(DEB, "installed", &["old-dep"])], false)
        .unwrap();
    p.begin(TX, UBUNTU, &["new-dep"]).unwrap();
    let mut p = reload(&p);
    assert_eq!(p.mark(Desktop), Expected);
    assert!(p.requires(Desktop, "old-dep") && p.requires(Desktop, "new-dep"));
    let pending = p.encode().unwrap();
    assert!(p.begin(OTHER, DEB, &[]).is_err());
    assert!(p.finish(OTHER, Desktop, true).is_err());
    assert!(p.retire(Desktop, &[]).is_err());
    assert_eq!(p.encode().unwrap(), pending);
    p.finish(TX, Desktop, true).unwrap();
    assert!(p.requires(Desktop, "old-dep"));
    assert!(!p.requires(Desktop, "new-dep"));
    assert!(p.finish(TX, Desktop, true).is_err());
}

#[test]
fn expectations_unconfirmed_install_survives_restart() {
    let mut p = Profile::default();
    p.begin(TX, DEB, &["helium-bin"]).unwrap();
    let mut p = reload(&p);
    p.observe(Desktop, &[], false).unwrap();
    assert_eq!(p.mark(Desktop), Expected);
    assert!(p.requires(Desktop, "helium-bin"));
    let mut aborted = reload(&p);
    aborted.finish(TX, Desktop, true).unwrap();
    assert_eq!(aborted.mark(Desktop), Never);
    p.finish(TX, Desktop, false).unwrap();
    assert_eq!(reload(&p).mark(Desktop), Expected);
    assert!(p.requires(Desktop, "helium-bin"));
}

#[test]
fn expectations_reject_invalid_evidence() {
    let mut p = Profile::default();
    let original = p.encode().unwrap();
    assert!(p.begin("bad-id", DEB, &[]).is_err());
    assert!(p.begin(TX, "helium-bin", &[]).is_err());
    assert!(p.begin(TX, DEB, &["../invalid"]).is_err());
    assert!(p.observe(Core, &[(DEB, "installed", &[])], false).is_err());
    assert_eq!(p.encode().unwrap(), original);
    for bytes in [&b"{}"[..], b"null", b"{", b"[]", b"{\"schema\":999}"] {
        assert!(Profile::decode(bytes).is_err());
    }
    let mut corrupted = original;
    corrupted.extend_from_slice(b"garbage");
    assert!(Profile::decode(&corrupted).is_err());
}

#[test]
fn expectations_invalid_observation_is_atomic() {
    let mut p = Profile::default();
    p.observe(Desktop, &[(DEB, "installed", &["old-dep"])], false)
        .unwrap();
    let before = p.encode().unwrap();
    for bad in ["", "unknown", "installed "] {
        assert!(p.observe(Desktop, &[(DEB, bad, &[])], false).is_err());
        assert!(
            p.observe(
                Desktop,
                &[(UBUNTU, "installed", &["new-dep"]), (DEB, bad, &[])],
                false
            )
            .is_err()
        );
        assert_eq!(p.encode().unwrap(), before);
    }
    p.retire(Desktop, &["config-files"]).unwrap();
    assert!(p.observe(Desktop, &[(DEB, "", &[])], false).is_err());
    p.observe(Desktop, &[(DEB, "config-files", &[])], false)
        .unwrap();
    assert_eq!(p.mark(Desktop), Retired);
}

#[test]
fn expectations_residual_provider_has_no_live_dependencies() {
    for active in ["installed", "half-configured"] {
        let mut p = Profile::default();
        p.observe(Desktop, &[(DEB, "installed", &["old-dep"])], false)
            .unwrap();
        p.observe(
            Desktop,
            &[
                (DEB, "config-files", &["old-dep"]),
                (UBUNTU, active, &["new-dep"]),
            ],
            false,
        )
        .unwrap();
        assert!(!p.requires(Desktop, "old-dep"));
        let mut p = reload(&p);
        p.observe(Desktop, &[], false).unwrap();
        assert_eq!(p.mark(Desktop), Expected);
        assert!(p.requires(Desktop, "new-dep"));
        assert!(!p.requires(Desktop, "old-dep"));
    }
}
