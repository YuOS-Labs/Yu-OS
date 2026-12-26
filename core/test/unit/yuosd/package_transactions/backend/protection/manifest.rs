use super::{Component, read_from};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

fn uid(dir: &Path) -> u32 {
    fs::metadata(dir).unwrap().uid()
}

fn owned(package: &str) -> Vec<String> {
    vec![package.to_owned()]
}

const CORE: &str = r#"{"schema":1,"package":"yuos-core","component":"core"}"#;

#[test]
fn accepts_only_matching_package_and_component() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (pkg, label, expected) in [
        ("yuos-core", "core", Component::Core),
        ("yuos-base", "base", Component::Base),
        ("yuos-desktop", "desktop", Component::Desktop),
        ("yuos-desktop-ubuntu", "desktop", Component::Desktop),
    ] {
        let path = root.join(format!("{pkg}.json"));
        let data = format!(r#"{{"schema":1,"component":"{label}","package":"{pkg}"}}"#);
        fs::write(&path, &data).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            read_from(root, uid(root), pkg, &owned(pkg)).unwrap(),
            Some(expected)
        );
        assert_eq!(fs::read_to_string(path).unwrap(), data);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 4);
}

#[test]
fn no_manifest_is_not_a_broken_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let missing = root.join("not-present");
    for path in [root, missing.as_path()] {
        assert_eq!(read_from(path, uid(root), "yuos-core", &[]).unwrap(), None);
    }
    assert!(!missing.exists());
    fs::write(root.join("yuos-core.json"), CORE).unwrap();
    assert_eq!(
        read_from(root, uid(root), "yuos-core", &owned("yuos-core:amd64")).unwrap(),
        Some(Component::Core)
    );
    for owners in [
        vec![],
        owned("yuos-base"),
        owned("yuos-core-extra"),
        owned("yuos-core:"),
        owned("yuos-core:amd64:arm64"),
        owned("helium-bin"),
        vec!["yuos-core".to_owned(), "other".to_owned()],
    ] {
        assert!(read_from(root, uid(root), "yuos-core", &owners).is_err());
    }
    for pkg in ["", "helium-bin", "../yuos-core", "yuos-core:amd64"] {
        assert!(read_from(root, uid(root), pkg, &owned(pkg)).is_err());
    }
}

#[test]
fn rejects_untrusted_or_nonregular_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("yuos-core.json");
    let check = |id| read_from(root, id, "yuos-core", &owned("yuos-core"));
    fs::write(&path, CORE).unwrap();
    assert!(check(uid(root) ^ 1).is_err());
    let alias = root.join("alias");
    symlink(root, &alias).unwrap();
    assert!(read_from(&alias, uid(root), "yuos-core", &owned("yuos-core")).is_err());
    fs::set_permissions(root, fs::Permissions::from_mode(0o770)).unwrap();
    assert!(check(uid(root)).is_err());
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    assert!(check(uid(root)).is_err());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(check(uid(root)).is_err());
    fs::remove_dir(&path).unwrap();
    let target = root.join("other");
    fs::write(&target, CORE).unwrap();
    symlink(&target, &path).unwrap();
    assert!(check(uid(root)).is_err());
    fs::remove_file(&target).unwrap();
    assert!(check(uid(root)).is_err());
    assert!(path.is_symlink());
}

#[test]
fn invalid_schema_or_identity_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("yuos-core.json");
    for data in [
        String::new(),
        CORE.replace("yuos-core", "yuos-base"),
        CORE.replace("\"core\"", "\"desktop\""),
        CORE.replace('1', "2"),
        CORE.replace('1', "\"1\""),
        CORE.replace('}', ",\"other\":true}"),
        CORE.replace('}', ",\"component\":\"core\"}"),
        format!("{CORE} trailing"),
        format!("{CORE}{}", " ".repeat(4096)),
    ] {
        fs::write(&path, &data).unwrap();
        assert!(read_from(root, uid(root), "yuos-core", &owned("yuos-core")).is_err());
    }
}
