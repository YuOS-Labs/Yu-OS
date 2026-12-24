use super::*;

#[test]
fn lookup_finds_known_tools() {
    assert!(lookup("fs.read_text").is_some());
    assert!(lookup("fs.list").is_some());
    assert!(lookup("kv.get").is_some());
    assert!(lookup("does.not.exist").is_none());
}

#[test]
fn list_names_covers_catalog() {
    let names = list_names();
    assert!(names.contains(&"fs.read_text"));
    assert_eq!(names.len(), CATALOG.len());
}

#[test]
fn catalog_names_are_unique_and_sane() {
    let mut seen = std::collections::HashSet::new();
    for t in CATALOG {
        assert!(
            seen.insert(t.name),
            "duplicate tool name in catalog: {}",
            t.name
        );
        assert!(
            t.name.contains('.'),
            "tool names should be ns.name: {}",
            t.name
        );
        assert!(!t.summary.is_empty());
        assert!(!t.args_schema.is_empty());
        assert!(!t.returns_schema.is_empty());
    }
}

#[test]
fn execute_rejects_unknown_tool() {
    let err = execute("nope.nope", "app", &json!({})).unwrap_err();
    assert!(err.to_string().contains("unknown tool"), "got: {err}");
    assert_eq!(err.wire_code(), "UNKNOWN_VERB");
}

#[test]
fn execute_rejects_missing_required_arg() {
    let err = execute("fs.read_text", "app", &json!({})).unwrap_err();
    assert!(err.to_string().contains("path"), "got: {err}");
    assert_eq!(err.wire_code(), "INVALID_ARGS");
}

#[test]
fn schemas_parse_as_json() {
    for t in CATALOG {
        serde_json::from_str::<Value>(t.args_schema).expect(t.name);
        serde_json::from_str::<Value>(t.returns_schema).expect(t.name);
    }
}

#[test]
fn derive_scope_uses_path_for_fs_tools() {
    let tool = lookup("fs.read_text").unwrap();
    let scope = derive_scope(tool, &json!({"path": "/tmp/x"})).unwrap();
    assert!(matches!(scope, Scope::Path(p) if p == "/tmp/x"));
}

#[test]
fn derive_scope_uses_name_for_kv_tools() {
    let tool = lookup("kv.get").unwrap();
    let scope = derive_scope(tool, &json!({"key": "user_pref"})).unwrap();
    assert!(matches!(scope, Scope::Name(n) if n == "user_pref"));
}

#[test]
fn fs_read_text_expands_tilde_before_io() {
    let _g = crate::test_env::lock_env();
    let dir = std::env::temp_dir().join(format!("yuos-tools-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("note.txt"), "hello").unwrap();

    let previous_home = std::env::var_os("HOME");
    std::env::set_var("HOME", &dir);
    let args = json!({"path": "~/note.txt"});
    let target =
        open_and_authorize_fs_target("~/note.txt", FsTargetKind::RegularFile, |_| Ok(())).unwrap();
    let result = impl_fs_read_text(&args, target);
    let scope = derive_scope(
        lookup("fs.read_text").unwrap(),
        &json!({"path": "~/note.txt"}),
    );
    match previous_home {
        Some(value) => std::env::set_var("HOME", value),
        None => std::env::remove_var("HOME"),
    }
    let _ = std::fs::remove_dir_all(&dir);

    let result = result.unwrap();
    assert_eq!(result["path"], "~/note.txt");
    assert_eq!(result["content"], "hello");
    assert!(matches!(
        scope.unwrap(),
        Scope::Path(path) if path == dir.join("note.txt").to_string_lossy()
    ));
}

#[test]
fn fs_list_only_reports_size_for_files() {
    let dir = std::env::temp_dir().join(format!("yuos-tools-list-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(dir.join("file.txt"), "hello").unwrap();

    let args = json!({"path": dir});
    let target = open_and_authorize_fs_target(
        args["path"].as_str().unwrap(),
        FsTargetKind::Directory,
        |_| Ok(()),
    )
    .unwrap();
    let result = impl_fs_list(&args, target).unwrap();
    let entries = result["entries"].as_array().unwrap();
    let file = entries
        .iter()
        .find(|entry| entry["name"] == "file.txt")
        .unwrap();
    let nested = entries
        .iter()
        .find(|entry| entry["name"] == "nested")
        .unwrap();
    assert_eq!(file["kind"], "file");
    assert_eq!(file["size"], 5);
    assert_eq!(nested["kind"], "dir");
    assert!(nested.get("size").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn fs_list_reports_symlink_without_following_target() {
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("yuos-tools-symlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("target.txt"), "hello").unwrap();
    symlink("target.txt", dir.join("link.txt")).unwrap();

    let args = json!({"path": dir});
    let target = open_and_authorize_fs_target(
        args["path"].as_str().unwrap(),
        FsTargetKind::Directory,
        |_| Ok(()),
    )
    .unwrap();
    let result = impl_fs_list(&args, target).unwrap();
    let link = result["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "link.txt")
        .unwrap();
    assert_eq!(link["kind"], "symlink");
    assert!(link.get("size").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn fs_read_text_keeps_authorized_descriptor_after_symlink_swap() {
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("yuos-tools-read-swap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let requested = dir.join("note.txt");
    let secret = dir.join("secret.txt");
    std::fs::write(&requested, "authorized content").unwrap();
    std::fs::write(&secret, "secret content").unwrap();
    let requested_text = requested.to_string_lossy().into_owned();
    let args = json!({"path": requested_text});

    let target = open_and_authorize_fs_target(
        args["path"].as_str().unwrap(),
        FsTargetKind::RegularFile,
        |opened_scope| {
            let grant = Scope::path(requested.to_string_lossy().into_owned());
            assert!(
                grant.covers(&opened_scope),
                "opened descriptor must be authorized as the requested file"
            );
            std::fs::remove_file(&requested).unwrap();
            symlink(&secret, &requested).unwrap();
            Ok(())
        },
    )
    .unwrap();
    let result = impl_fs_read_text(&args, target).unwrap();

    assert_eq!(result["content"], "authorized content");
    assert_eq!(
        std::fs::read_to_string(&requested).unwrap(),
        "secret content"
    );
    let _ = std::fs::remove_file(&requested);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn fs_read_text_rejects_final_symlink_without_authorizing_it() {
    use std::cell::Cell;
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("yuos-tools-read-nofollow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret.txt");
    let link = dir.join("link.txt");
    std::fs::write(&secret, "secret content").unwrap();
    symlink(&secret, &link).unwrap();
    let authorized = Cell::new(false);

    let result = open_and_authorize_fs_target(
        link.to_string_lossy().as_ref(),
        FsTargetKind::RegularFile,
        |_| {
            authorized.set(true);
            Ok(())
        },
    );

    assert!(result.is_err(), "a final symlink must not be opened");
    assert!(
        !authorized.get(),
        "a rejected symlink must not reach capability authorization"
    );
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn fs_list_keeps_authorized_directory_after_path_swap() {
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("yuos-tools-list-swap-{}", std::process::id()));
    let requested = dir.join("requested");
    let moved = dir.join("opened");
    let secret = dir.join("secret");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&requested).unwrap();
    std::fs::create_dir_all(&secret).unwrap();
    std::fs::write(requested.join("authorized.txt"), "allowed").unwrap();
    std::fs::write(secret.join("secret.txt"), "secret").unwrap();
    let args = json!({"path": requested});

    let target = open_and_authorize_fs_target(
        args["path"].as_str().unwrap(),
        FsTargetKind::Directory,
        |opened_scope| {
            let grant = Scope::path(requested.to_string_lossy().into_owned());
            assert!(
                grant.covers(&opened_scope),
                "opened descriptor must be authorized as the requested directory"
            );
            std::fs::rename(&requested, &moved).unwrap();
            symlink(&secret, &requested).unwrap();
            Ok(())
        },
    )
    .unwrap();
    let result = impl_fs_list(&args, target).unwrap();
    let entries = result["entries"].as_array().unwrap();

    assert!(entries
        .iter()
        .any(|entry| entry["name"] == "authorized.txt"));
    assert!(!entries.iter().any(|entry| entry["name"] == "secret.txt"));
    let _ = std::fs::remove_file(&requested);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn fs_list_rejects_final_symlink_without_authorizing_it() {
    use std::cell::Cell;
    use std::os::unix::fs::symlink;

    let dir = std::env::temp_dir().join(format!("yuos-tools-list-nofollow-{}", std::process::id()));
    let target = dir.join("target");
    let link = dir.join("link");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&target).unwrap();
    symlink(&target, &link).unwrap();
    let authorized = Cell::new(false);

    let result = open_and_authorize_fs_target(
        link.to_string_lossy().as_ref(),
        FsTargetKind::Directory,
        |_| {
            authorized.set(true);
            Ok(())
        },
    );

    assert!(
        result.is_err(),
        "a final directory symlink must not be opened"
    );
    assert!(
        !authorized.get(),
        "a rejected directory symlink must not reach capability authorization"
    );
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sanitize_key_replaces_special_chars() {
    // sanitize_key now anchors the on-disk name with a 16-hex
    // SHA-256 prefix so visually-similar keys ("a/b" vs "a:b")
    // get distinct files. The human-readable suffix only
    // contains [A-Za-z0-9_-] and is informational. We check both
    // shape and uniqueness.
    let a = sanitize_key("a-b_c");
    let b = sanitize_key("a/b");
    let c = sanitize_key("../etc/passwd");
    // 16 hex chars + `.` + suffix (or just 16 hex chars when the
    // suffix is empty).
    for k in [&a, &b, &c] {
        let prefix: String = k.chars().take(16).collect();
        assert_eq!(prefix.len(), 16);
        assert!(prefix.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(
            k.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'),
            "unexpected non-alphanumeric byte in sanitized key {k:?}",
        );
    }
    // Visually-similar but semantically distinct keys must NOT
    // collide on disk.
    assert_ne!(sanitize_key("a/b"), sanitize_key("a:b"));
    assert_ne!(sanitize_key("foo bar"), sanitize_key("foo_bar"));
}
