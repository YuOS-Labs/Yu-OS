use super::super::{expectations::Profile, manifest::Component::Desktop, profile::Mark};
use super::{Origin, Store};
use std::fs;
use std::os::unix::fs::MetadataExt;

const TX: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "1123456789abcdef0123456789abcdef";
const PROVIDERS: &[(&str, &[&str])] = &[("yuos-desktop", &["helium-bin"])];
fn store(root: &std::path::Path) -> Store {
    Store::at(root.join("lifecycle"), fs::metadata(root).unwrap().uid())
}
#[test]
fn settlement_preserves_other_transaction() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    s.save(&Profile::default()).unwrap();
    s.begin_install(TX, PROVIDERS).unwrap();
    s.begin_install(OTHER, &[("yuos-core", &["liba"])]).unwrap();
    let s = store(root.path());
    assert!(s.finish_if_pending(TX, true).unwrap());
    assert_eq!(s.load().unwrap().0.mark(Desktop), Mark::Never);
    s.finish_install(OTHER, false).unwrap();
    s.begin_install(OTHER, PROVIDERS).unwrap();
    let before = s.load().unwrap();
    let path = root.path().join("lifecycle/profile.json");
    let inode = fs::metadata(&path).unwrap().ino();
    assert!(!s.finish_if_pending(TX, true).unwrap());
    assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    assert_eq!(s.load().unwrap(), before);
    assert!(s.finish_if_pending(OTHER, false).unwrap());
    assert!(!s.finish_if_pending(OTHER, true).unwrap());
    let p = s.load().unwrap().0;
    assert_eq!(p.mark(Desktop), Mark::Expected);
    assert!(p.requires(Desktop, "helium-bin"));
}
#[test]
fn settlement_rejects_bad_state() {
    let root = tempfile::tempdir().unwrap();
    let s = store(root.path());
    assert!(s.finish_if_pending(TX, false).is_err());
    assert!(!root.path().join("lifecycle").exists());
    s.save(&Profile::default()).unwrap();
    s.begin_install(TX, PROVIDERS).unwrap();
    for invalid in ["", &"F".repeat(32), &"f".repeat(33)] {
        assert!(s.finish_if_pending(invalid, false).is_err());
    }
    let file = root.path().join("lifecycle/profile.json");
    let bytes = fs::read(&file).unwrap();
    fs::remove_file(root.path().join("lifecycle/initialized")).unwrap();
    assert_eq!(s.load().unwrap().1, Origin::Interrupted);
    assert!(s.finish_if_pending(TX, true).is_err());
    assert_eq!(fs::read(&file).unwrap(), bytes);
    fs::write(&file, b"broken").unwrap();
    assert_eq!(s.load().unwrap().1, Origin::Damaged);
    assert!(s.finish_if_pending(TX, true).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"broken");
}
#[test]
fn settlement_save_error_needs_reread() {
    use crate::test_env::{TestEnvVarGuard, lock_env};
    let _lock = lock_env();
    for point in ["file_fsync", "rename", "after_rename"] {
        let root = tempfile::tempdir().unwrap();
        let s = store(root.path());
        s.save(&Profile::default()).unwrap();
        s.begin_install(TX, PROVIDERS).unwrap();
        {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", point);
            assert!(s.finish_if_pending(TX, false).is_err());
        }
        let s = store(root.path());
        let (p, origin) = s.load().unwrap();
        assert_eq!(origin, Origin::Ready);
        assert!(p.requires(Desktop, "helium-bin"));
        assert_eq!(
            s.finish_if_pending(TX, false).unwrap(),
            point != "after_rename"
        );
        assert!(!s.finish_if_pending(TX, true).unwrap());
        assert_eq!(s.load().unwrap().0.mark(Desktop), Mark::Expected);
    }
}

#[test]
fn settlement_requires_durable_absence() {
    use crate::test_env::{TestEnvVarGuard, lock_env};
    let _lock = lock_env();
    for unchanged in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let s = store(root.path());
        s.save(&Profile::default()).unwrap();
        s.begin_install(TX, PROVIDERS).unwrap();
        s.begin_install(OTHER, &[("yuos-core", &["liba"])]).unwrap();
        {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", "after_rename");
            assert!(s.finish_if_pending(TX, unchanged).is_err());
        }

        // The new profile is visible, but the request must remain recoverable
        // until the component directory entry is durable.
        let s = store(root.path());
        let visible = s.load().unwrap();
        assert_eq!(visible.1, Origin::Ready);
        let expected = if unchanged {
            Mark::Never
        } else {
            Mark::Expected
        };
        assert_eq!(visible.0.mark(Desktop), expected);
        let files =
            ["profile.json", "initialized"].map(|name| root.path().join("lifecycle").join(name));
        let inodes = || {
            files
                .each_ref()
                .map(|file| fs::metadata(file).unwrap().ino())
        };
        let before = inodes();
        for point in ["dir_fsync", "dir_open"] {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", point);
            let error = s.finish_if_pending(TX, unchanged).unwrap_err();
            assert!(!error.is_empty());
            assert!(!error.contains(point));
            assert!(!error.contains(root.path().to_str().unwrap()));
            assert_eq!(inodes(), before);
            assert_eq!(s.load().unwrap(), visible);
        }
        assert!(!s.finish_if_pending(TX, unchanged).unwrap());
        assert_eq!(inodes(), before);
        assert_eq!(s.load().unwrap(), visible);
        assert!(s.finish_if_pending(OTHER, false).unwrap());
    }
}
