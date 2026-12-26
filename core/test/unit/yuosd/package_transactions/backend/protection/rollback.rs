use super::super::manifest::Component::{Base, Core, Desktop};
use super::read_from;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

const VALID: &str = r#"{"saved_at":"2026-01-03T11:00:00+00:00","packages":{"yuos-core":"1:2.0+1~deb-2","yuos-desktop-ubuntu":"2.1"},"archives":{"file.deb":[1,"hash"]}}"#;

#[test]
fn no_history_is_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("updates");
    let uid = fs::metadata(tmp.path()).unwrap().uid();
    assert!(read_from(&dir, uid).unwrap().is_empty());
    assert!(!dir.exists());
    fs::create_dir(&dir).unwrap();
    assert!(read_from(&dir, uid).unwrap().is_empty());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}

#[test]
fn matches_updater_format_and_both_desktops() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let uid = fs::metadata(dir).unwrap().uid();
    let file = dir.join("rollback.json");
    fs::write(&file, VALID).unwrap();
    let found = read_from(dir, uid).unwrap();
    assert!(found.contains(&Core) && found.contains(&Desktop) && !found.contains(&Base));
    assert_eq!(fs::read_to_string(&file).unwrap(), VALID);
    fs::write(
        file,
        r#"{"packages":{"yuos-base":"1","yuos-desktop":"2","yuos-desktop-ubuntu":"2"}}"#,
    )
    .unwrap();
    let found = read_from(dir, uid).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.contains(&Base) && found.contains(&Desktop));
}

#[test]
fn malformed_is_not_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let uid = fs::metadata(dir).unwrap().uid();
    for data in [
        "",
        "null",
        "{}",
        r#"[{"yuos-core":"1"}]"#,
        r#"{"packages":{}}"#,
        r#"{"packages":{"yuos-core":"1","yuos-core":"2"}}"#,
        r#"{"packages":{"yuos-core":"1"},"packages":{"yuos-base":"2"}}"#,
        r#"{"packages":{"unknown":"3"}}"#,
        r#"{"packages":{"yuos-base":"v3"}}"#,
        r#"{"packages":{"yuos-core":1}}"#,
        r#"{"packages":{"yuos-base":"1\n"}}"#,
    ] {
        fs::write(dir.join("rollback.json"), data).unwrap();
        assert!(read_from(dir, uid).is_err(), "{data}");
    }
    fs::write(
        dir.join("rollback.json"),
        format!("{VALID}{}", " ".repeat(1 << 20)),
    )
    .unwrap();
    assert!(read_from(dir, uid).is_err());
}

#[test]
fn ignored_fields_still_require_valid_utf8() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let uid = fs::metadata(dir).unwrap().uid();
    let file = dir.join("rollback.json");
    for (bytes, valid) in [
        ("记录".as_bytes(), true),
        (b"\xff".as_slice(), false),
        (b"\xe2\x82".as_slice(), false),
    ] {
        let data = [
            br#"{"packages":{"yuos-base":"1"},"saved_at":""#.as_slice(),
            bytes,
            br#""}"#.as_slice(),
        ]
        .concat();
        fs::write(&file, &data).unwrap();
        let result = read_from(dir, uid);
        if valid {
            assert_eq!(result.unwrap(), vec![Base]);
        } else {
            assert!(result.is_err(), "accepted invalid UTF-8: {result:?}");
        }
        assert_eq!(fs::read(&file).unwrap(), data);
    }
}

#[test]
fn rejects_untrusted_directory_or_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let uid = fs::metadata(dir).unwrap().uid();
    let file = dir.join("rollback.json");
    fs::write(&file, VALID).unwrap();
    assert!(read_from(dir, uid.wrapping_add(1)).is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(read_from(dir, uid).is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(read_from(dir, uid).is_err());
}

#[test]
fn rejects_indirection_and_nonregular_objects() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let uid = fs::metadata(dir).unwrap().uid();
    let file = dir.join("rollback.json");
    let target = dir.join("other");
    fs::write(&target, VALID).unwrap();
    symlink(&target, &file).unwrap();
    assert!(read_from(dir, uid).is_err());
    fs::remove_file(&file).unwrap();
    fs::hard_link(&target, &file).unwrap();
    assert!(read_from(dir, uid).is_err());
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(read_from(dir, uid).is_err());
    symlink(dir, dir.join("alias")).unwrap();
    assert!(read_from(&dir.join("alias"), uid).is_err());
}
