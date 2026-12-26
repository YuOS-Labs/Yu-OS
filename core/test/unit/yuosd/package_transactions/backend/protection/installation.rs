use super::super::{
    expectations::Profile,
    manifest::Component::{Core, Desktop},
    profile::Mark,
    profile_store::Origin,
};
use super::Store;
use std::fs;
use std::os::unix::fs::MetadataExt;
const TX: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "1123456789abcdef0123456789abcdef";
const PROVIDERS: &[(&str, &[&str])] =
    &[("yuos-desktop", &["helium-bin"]), ("yuos-core", &["liba"])];
fn store(root: &std::path::Path) -> Store {
    Store::at(root.join("lifecycle"), fs::metadata(root).unwrap().uid())
}

#[test]
fn installation_commit_and_reopen() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    s.save(&Profile::default()).unwrap();
    s.begin_install(TX, PROVIDERS).unwrap();
    let s = store(root.path());
    let p = s.load().unwrap().0;
    assert!(p.requires(Desktop, "helium-bin") && p.requires(Core, "liba"));
    assert!(s.begin_install(OTHER, PROVIDERS).is_err());
    assert!(s.finish_install(OTHER, true).is_err());
    assert_eq!(s.load().unwrap().0, p);
    s.finish_install(TX, false).unwrap();
    assert!(s.finish_install(TX, true).is_err());
    let p = s.load().unwrap().0;
    assert!(p.requires(Desktop, "helium-bin") && p.requires(Core, "liba"));
    s.begin_install(OTHER, PROVIDERS).unwrap();
}

#[test]
fn installation_save_error_requires_reread() {
    use crate::test_env::{TestEnvVarGuard, lock_env};

    let _lock = lock_env();
    for point in ["file_fsync", "rename", "after_rename"] {
        let root = tempfile::tempdir().unwrap();
        let s = store(root.path());
        let original = Profile::default();
        s.save(&original).unwrap();
        let mut pending = original.clone();
        pending.begin_batch(TX, PROVIDERS).unwrap();
        {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", point);
            assert!(s.begin_install(TX, PROVIDERS).is_err());
        }
        let s = store(root.path());
        let (seen, origin) = s.load().unwrap();
        assert_eq!(origin, Origin::Ready);
        if point == "after_rename" {
            assert_eq!(seen, pending);
        } else {
            assert_eq!(seen, original);
            s.begin_install(TX, PROVIDERS).unwrap();
        }

        // Without proof that nothing changed, either visible outcome must stay protected.
        {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", point);
            assert!(s.finish_install(TX, false).is_err());
        }
        let (seen, origin) = store(root.path()).load().unwrap();
        assert_eq!(origin, Origin::Ready);
        if point == "after_rename" {
            pending.finish_batch(TX, false).unwrap();
        }
        assert_eq!(seen, pending);
        assert!(seen.requires(Desktop, "helium-bin") && seen.requires(Core, "liba"));
    }
}

#[test]
fn installation_rollback_on_proof() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    let mut p = Profile::default();
    p.observe(Desktop, &[("yuos-desktop", "installed", &["prior"])], false)
        .unwrap();
    s.save(&p).unwrap();
    s.begin_install(TX, PROVIDERS).unwrap();
    s.finish_install(TX, true).unwrap();
    assert_eq!(s.load().unwrap().0, p);
    assert_eq!(p.mark(Core), Mark::Never);
}

#[test]
fn installation_refuses_unready() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    let path = root.path().join("lifecycle");
    let file = path.join("profile.json");
    for origin in [Origin::New, Origin::Interrupted, Origin::Damaged] {
        if origin == Origin::Interrupted {
            s.save(&Profile::default()).unwrap();
            fs::remove_file(path.join("initialized")).unwrap();
        } else if origin == Origin::Damaged {
            fs::write(&file, b"broken").unwrap();
        }
        assert_eq!(s.load().unwrap().1, origin);
        let before = fs::read(&file).ok();
        assert!(s.begin_install(TX, PROVIDERS).is_err());
        assert!(s.finish_install(TX, false).is_err());
        assert_eq!(s.load().unwrap().1, origin);
        assert_eq!(fs::read(&file).ok(), before);
        assert!(!path.join("initialized").exists());
    }
}

#[test]
fn installation_invalid_tail_no_write() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    s.save(&Profile::default()).unwrap();
    let path = root.path().join("lifecycle/profile.json");
    let before = fs::metadata(&path).unwrap().ino();
    let error = s
        .begin_install(TX, &[("yuos-core", &["liba"]), ("private-input", &[])])
        .unwrap_err();
    assert!(!error.is_empty() && !error.contains("private-input"));
    assert_eq!(fs::metadata(&path).unwrap().ino(), before);
    assert_eq!(s.load().unwrap().0, Profile::default());
}
