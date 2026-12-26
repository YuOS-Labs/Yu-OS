fn row(package: &str, status: &str, dep: &str, pre: &str) -> String {
    format!("{package}\t1:2.0-1\tamd64\t{status}\t{dep}\t{pre}\talias\tforeign\n")
}

#[test]
fn candidate_matches_exact_archive() {
    // The archive inspector accepts both limits, including the architecture prefix.
    let name = "a".repeat(255);
    let arch = "b".repeat(247);
    let data = row(&name, "installed", "", "").replace("amd64", &arch);
    assert_eq!(
        super::candidate_dependencies(&name, "1:2.0-1", &arch, data.as_bytes()).unwrap(),
        None
    );
    let data = row("yuos-core", "installed", "dep", "").replace("amd64", &arch);
    assert_eq!(
        super::candidate_dependencies("yuos-core", "1:2.0-1", &arch, data.as_bytes())
            .unwrap()
            .unwrap(),
        ["dep"]
    );
    for name in [
        "yuos-core",
        "yuos-base",
        "yuos-desktop",
        "yuos-desktop-ubuntu",
    ] {
        let data = row(
            name,
            "installed",
            "new-dep:any (>= 2) | other:amd64, shared",
            "early, shared",
        );
        assert_eq!(
            super::candidate_dependencies(name, "1:2.0-1", "amd64", data.as_bytes())
                .unwrap()
                .unwrap(),
            ["early", "new-dep", "other", "shared"]
        );
        let empty = row(name, "installed", "", "");
        assert_eq!(
            super::candidate_dependencies(name, "1:2.0-1", "amd64", empty.as_bytes()).unwrap(),
            Some(vec![])
        );
    }
    let app = row("yuos-desktop-extra", "installed", "normal", "");
    assert_eq!(
        super::candidate_dependencies("yuos-desktop-extra", "1:2.0-1", "amd64", app.as_bytes())
            .unwrap(),
        None
    );
}

#[test]
fn candidate_rejects_mismatched_metadata() {
    // Both sides can agree on a value the archive inspector would reject.
    let long_name = "a".repeat(256);
    let long_arch = "a".repeat(248); // validate_package_name also counts "fixture:".
    for (name, arch) in [
        ("Bad_Name", "amd64"),
        ("Bad", "amd64"),
        ("bad_name", "amd64"),
        (long_name.as_str(), "amd64"),
        ("yuos-core", long_arch.as_str()),
    ] {
        let data = row(name, "installed", "dep", "").replace("amd64", arch);
        assert!(
            super::candidate_dependencies(name, "1:2.0-1", arch, data.as_bytes()).is_err(),
            "accepted invalid archive identity: {name} / {arch}"
        );
    }
    let source = row("yuos-desktop", "installed", "abc", "");
    for (name, version, arch) in [
        ("yuos-desktop-ubuntu", "1:2.0-1", "amd64"),
        ("ordinary", "1:2.0-1", "amd64"),
        ("yuos-desktop", "1:2.0-2", "amd64"),
        ("yuos-desktop", "1:2.0-1", "arm64"),
        ("yuos-desktop", "1:2.0-1", ""),
        ("yuos-desktop:amd64", "1:2.0-1", "amd64"),
    ] {
        assert!(super::candidate_dependencies(name, version, arch, source.as_bytes()).is_err());
    }
    for version in ["", "bad-version", "2:"] {
        let data = source.replace("1:2.0-1", version);
        assert!(
            super::candidate_dependencies("yuos-desktop", version, "amd64", data.as_bytes())
                .is_err()
        );
    }
}

#[test]
fn candidate_rejects_partial_or_multiple_rows() {
    let source = row("yuos-core", "installed", "good", "");
    let extra = row("another", "installed", "", "");
    for data in [
        format!("{source}{extra}").into_bytes(),
        format!("{extra}{source}").into_bytes(),
        source.trim_end().as_bytes().to_vec(),
        source.replace("installed", "unpacked").into_bytes(),
        source.replace("good", "secret-name |").into_bytes(),
        source.replace("good", "secret-name\r").into_bytes(),
        vec![0xff, b'\n'],
        vec![],
    ] {
        let error =
            super::candidate_dependencies("yuos-core", "1:2.0-1", "amd64", &data).unwrap_err();
        assert!(!error.contains("secret-name"));
    }
}
