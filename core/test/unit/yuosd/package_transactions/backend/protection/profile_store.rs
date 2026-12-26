use super::super::{expectations::Profile, manifest::Component::Desktop, profile::Mark};
use super::{Origin, Store};
use crate::test_env::{lock_env, TestEnvVarGuard};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;

fn store(root: &Path) -> Store {
    Store::at(root.join("lifecycle"), fs::metadata(root).unwrap().uid())
}

fn pending() -> Profile {
    let mut profile = Profile::default();
    profile
        .begin(
            "0123456789abcdef0123456789abcdef",
            "yuos-desktop",
            &["helium-bin"],
        )
        .unwrap();
    profile
}

#[test]
fn store_first_read() {
    let tmp = tempfile::tempdir().unwrap();
    let (profile, origin) = store(tmp.path()).load().unwrap();
    assert_eq!(origin, Origin::New);
    assert_eq!(profile.mark(Desktop), Mark::Never);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn store_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("lifecycle");
    let profile = pending();
    store(tmp.path()).save(&profile).unwrap();
    assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    for name in ["profile.json", "initialized"] {
        assert_eq!(fs::metadata(dir.join(name)).unwrap().mode() & 0o777, 0o600);
    }
    let bytes = fs::read(dir.join("profile.json")).unwrap();
    assert_eq!(bytes, profile.encode().unwrap());
    for _ in 0..10 {
        let (p, state) = store(tmp.path()).load().unwrap();
        assert_eq!(state, Origin::Ready);
        assert!(p.requires(Desktop, "helium-bin"));
        assert_eq!(p.encode().unwrap(), bytes);
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
}

#[test]
fn store_interrupted_first_write() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("lifecycle");
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    fs::remove_file(dir.join("initialized")).unwrap();
    let (p, origin) = s.load().unwrap();
    assert_eq!(origin, Origin::Interrupted);
    assert!(p.requires(Desktop, "helium-bin"));
    assert!(!dir.join("initialized").exists());
    s.save(&p).unwrap();
    assert_eq!(s.load().unwrap().1, Origin::Ready);
}

#[test]
fn store_lost_record() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("lifecycle/profile.json");
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    fs::remove_file(&file).unwrap();
    let (mut p, origin) = s.load().unwrap();
    assert_eq!(origin, Origin::Damaged);
    assert_eq!(p.mark(Desktop), Mark::Unconfirmed);
    p.observe(
        Desktop,
        &[("yuos-desktop", "installed", &["helium-bin"])],
        false,
    )
    .unwrap();
    assert_eq!(p.mark(Desktop), Mark::Expected);
    assert!(!file.exists());
}

#[test]
fn store_corrupt_record() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("lifecycle");
    let file = dir.join("profile.json");
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    fs::write(&file, b"{truncated").unwrap();
    let (p, origin) = s.load().unwrap();
    assert_eq!(origin, Origin::Damaged);
    assert_eq!(p.mark(Desktop), Mark::Unconfirmed);
    assert_eq!(fs::read(&file).unwrap(), b"{truncated");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    s.save(&p).unwrap();
    assert_eq!(s.load().unwrap().1, Origin::Ready);
    assert!(fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        path != file && path.is_file() && fs::read(path).unwrap() == b"{truncated"
    }));
}

#[test]
fn store_unsafe_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let s = store(tmp.path());
    let dir = tmp.path().join("lifecycle");
    let target = tmp.path().join("other");
    fs::create_dir(&target).unwrap();
    symlink(&target, &dir).unwrap();
    assert!(s.load().is_err());
    assert!(s.save(&pending()).is_err());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    fs::remove_file(&dir).unwrap();
    s.save(&pending()).unwrap();
    let wrong = Store::at(dir.clone(), fs::metadata(&dir).unwrap().uid() ^ 1);
    assert!(wrong.load().is_err());
    assert!(wrong.save(&pending()).is_err());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(s.load().is_err());
    assert!(s.save(&pending()).is_err());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join("profile.json");
    fs::remove_file(&file).unwrap();
    let sentinel = target.join("sentinel");
    fs::write(&sentinel, b"keep").unwrap();
    symlink(&sentinel, &file).unwrap();
    assert!(s.load().is_err());
    assert!(s.save(&pending()).is_err());
    assert!(file.is_symlink());
    assert_eq!(fs::read(sentinel).unwrap(), b"keep");
}

#[test]
fn store_shared_files_are_rejected() {
    for name in ["profile.json", "initialized"] {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.save(&pending()).unwrap();
        let dir = tmp.path().join("lifecycle");
        let path = dir.join(name);
        let other = tmp.path().join("other");
        fs::write(&other, b"unrelated").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_file(&path).unwrap();
        fs::hard_link(&other, &path).unwrap();
        let loaded = s.load();
        let saved = s.save(&pending());
        assert_eq!(fs::metadata(&other).unwrap().mode() & 0o777, 0o644);
        assert_eq!(fs::read(&other).unwrap(), b"unrelated");
        assert_eq!(
            fs::metadata(&path).unwrap().ino(),
            fs::metadata(&other).unwrap().ino()
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert!(loaded.is_err() && saved.is_err());
    }
}

#[test]
fn store_recovery_after_failed_replacement() {
    let _lock = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("lifecycle");
    let file = dir.join("profile.json");
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    fs::write(&file, b"damaged").unwrap();
    {
        let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", "rename");
        assert!(s.save(&Profile::unconfirmed()).is_err());
    }
    assert_eq!(fs::read(&file).unwrap(), b"damaged");
    assert_eq!(fs::metadata(&file).unwrap().nlink(), 1);
    let (p, state) = s.load().unwrap();
    assert_eq!(state, Origin::Damaged);
    s.save(&p).unwrap();
    assert_eq!(s.load().unwrap().1, Origin::Ready);
    assert!(fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        path != file && path.is_file() && fs::read(path).unwrap() == b"damaged"
    }));
}

#[test]
fn store_evidence_survives_interrupted_save() {
    let _lock = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("lifecycle");
    let file = dir.join("profile.json");
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    fs::write(&file, b"damaged").unwrap();
    {
        let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", "after_rename");
        assert!(s.save(&Profile::unconfirmed()).is_err());
    }
    // The evidence became visible, but the live file has not been replaced.
    let copies = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path != &file && fs::read(path).unwrap() == b"damaged")
        .collect::<Vec<_>>();
    assert_eq!(copies.len(), 1);
    let evidence = &copies[0];
    assert_ne!(
        fs::metadata(evidence).unwrap().ino(),
        fs::metadata(&file).unwrap().ino()
    );
    assert_eq!(fs::metadata(evidence).unwrap().mode() & 0o777, 0o600);
    assert_eq!(s.load().unwrap().1, Origin::Damaged);
    fs::write(&file, b"later damage").unwrap();
    assert_eq!(fs::read(evidence).unwrap(), b"damaged");
    s.save(&Profile::unconfirmed()).unwrap();
    assert_eq!(fs::read(evidence).unwrap(), b"damaged");
    assert_eq!(s.load().unwrap().1, Origin::Ready);
}

#[test]
fn store_evidence_read_error_is_visible() {
    let tmp = tempfile::tempdir().unwrap();
    let s = store(tmp.path());
    s.save(&pending()).unwrap();
    let dir = tmp.path().join("lifecycle");
    let file = dir.join("profile.json");
    let copy = dir.join("profile.json.damaged-0123456789abcdef0123456789abcdef");
    fs::write(&file, b"broken").unwrap();
    fs::write(&copy, b"original evidence").unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0)).unwrap();
    // A privileged test runner can read mode 0000. Exercise the same error path
    // using an invalid file type in that case.
    match fs::read(&copy) {
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied),
        Ok(_) => {
            fs::remove_file(&copy).unwrap();
            fs::create_dir(&copy).unwrap();
        }
    }
    let result = s.save(&Profile::unconfirmed());
    assert!(result.is_err(), "unexpected save result: {result:?}");
    assert_eq!(fs::read(&file).unwrap(), b"broken");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    if copy.is_file() {
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"original evidence");
    } else {
        assert!(copy.is_dir());
    }
}

#[test]
fn store_failed_write() {
    let _lock = lock_env();
    for point in ["file_fsync", "rename", "after_rename"] {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        s.save(&pending()).unwrap();
        {
            let _guard = TestEnvVarGuard::set("YUOS_TEST_PERSISTENCE_FAILPOINT", point);
            assert!(s.save(&Profile::unconfirmed()).is_err());
        }
        let (p, state) = s.load().unwrap();
        assert_eq!(state, Origin::Ready);
        if point == "after_rename" {
            assert_eq!(p.mark(Desktop), Mark::Unconfirmed);
        } else {
            assert!(p.requires(Desktop, "helium-bin"));
        }
    }
}
