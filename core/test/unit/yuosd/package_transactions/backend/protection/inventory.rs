use super::parse_inventory;

fn row(package: &str, status: &str, dep: &str, pre: &str) -> String {
    format!("{package}\t1:2.0-1\tamd64\t{status}\t{dep}\t{pre}\talias\tforeign\n")
}

#[test]
fn distinguishes_absent_from_invalid() {
    assert!(
        parse_inventory(row("yuos-desktop-extra", "installed", "irrelevant", "").as_bytes())
            .unwrap()
            .is_empty()
    );
    for bytes in [
        b"".as_slice(),
        b"\n",
        b"\xff\n",
        b"yuos-desktop\tinstalled\n",
        b"xx\0\tv\tall\tinstalled\t\t\t\t\n",
    ] {
        assert!(parse_inventory(bytes).is_err());
    }
    let full = row("yuos-desktop", "installed", "helium-bin", "");
    assert!(parse_inventory(full.trim_end_matches('\n').as_bytes()).is_err());
    assert!(
        parse_inventory(format!("{full}{}", row("yuos-base", "future", "", "")).as_bytes())
            .is_err()
    );
}

#[test]
fn observes_every_state() {
    for state in [
        "installed",
        "half-installed",
        "unpacked",
        "half-configured",
        "triggers-awaited",
        "triggers-pending",
        "config-files",
        "not-installed",
    ] {
        let data = row("yuos-desktop:amd64", state, "helium-bin", "");
        let parsed = parse_inventory(data.as_bytes()).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].package, "yuos-desktop");
        assert_eq!(parsed[0].architecture, "amd64");
        assert_eq!(parsed[0].status, state);
    }
    let empty = b"yuos-base\t\t\tnot-installed\t\t\t\t\n";
    assert_eq!(parse_inventory(empty).unwrap()[0].status, "not-installed");
}

#[test]
fn includes_only_matching_providers() {
    let names = [
        "yuos-desktop",
        "yuos-desktop-ubuntu",
        "yuos-core",
        "yuos-base",
    ];
    let mut data = row("helium-bin", "installed", "", "");
    for name in names {
        data += &row(name, "installed", "", "");
    }
    let parsed = parse_inventory(data.as_bytes()).unwrap();
    assert_eq!(parsed.len(), 4);
    for name in names {
        assert!(parsed.iter().any(|entry| entry.package == name));
    }
}

#[test]
fn preserves_relations_and_extracts_alternatives() {
    let dep = "helium-bin(>=1:2.3-1), libx++:any | libx-alt:amd64 (<< 3.1), libfoo.1";
    let pre = "init-system:native, helium-bin";
    let data = row("yuos-desktop", "half-installed", dep, pre);
    let parsed = parse_inventory(data.as_bytes()).unwrap();
    let item = &parsed[0];
    assert_eq!(item.depends, dep);
    assert_eq!(item.pre_depends, pre);
    let mut deps = item.dependencies.clone();
    deps.sort();
    assert_eq!(
        deps,
        [
            "helium-bin",
            "init-system",
            "libfoo.1",
            "libx++",
            "libx-alt"
        ]
    );
}

#[test]
fn rejects_partial_relations_and_duplicate_providers() {
    for dep in [
        "helium-bin |",
        "aa,,bb",
        "pkg (= )",
        "pk:g:h",
        "foo (>= 1",
        "foo trailing",
        "aa | %bad",
        "pkg:",
        "foo [amd64]",
    ] {
        assert!(
            parse_inventory(row("yuos-core", "installed", dep, "").as_bytes()).is_err(),
            "{dep}"
        );
    }
    let data = row("yuos-base", "installed", "", "");
    assert!(parse_inventory(data.repeat(2).as_bytes()).is_err());
    assert!(
        parse_inventory(format!("{data}{}", data.replace("amd64", "arm64")).as_bytes()).is_err()
    );
    assert!(parse_inventory(row("yuos-core:arm64", "installed", "", "").as_bytes()).is_err());
}

#[test]
fn dependency_versions_have_complete_parts() {
    for (version, valid) in [
        ("1:2.0~rc-1", true),
        ("1:2:3-4-5+deb.1~rc", true),
        ("2.1", true),
        ("1:", false),
        ("x:1", false),
        ("1-", false),
        (":", false),
        ("1:2-3:4", false),
        ("1:-1", false),
    ] {
        let rel = format!("libfoo(>={version})");
        for (dep, pre) in [(rel.as_str(), ""), ("", rel.as_str())] {
            let data = row("yuos-core", "installed", dep, pre);
            assert_eq!(
                parse_inventory(data.as_bytes()).is_ok(),
                valid,
                "Depends={dep}, Pre-Depends={pre}"
            );
        }
    }
}

#[test]
fn missing_architecture_is_not_an_empty_qualifier() {
    let plain = b"yuos-base\t\t\tnot-installed\t\t\t\t\n";
    let invalid = b"yuos-base:\t\t\tnot-installed\t\t\t\t\n";
    assert_eq!(parse_inventory(plain).unwrap()[0].package, "yuos-base");
    assert!(parse_inventory(invalid).is_err());
}

#[test]
fn bounds_entire_snapshot() {
    let data = row("unrelated", "installed", "", "").repeat(8193);
    assert!(parse_inventory(data.as_bytes()).is_err());
    let data = row("unrelated", "installed", &"x".repeat(16 * 1024 * 1024), "");
    assert!(parse_inventory(data.as_bytes()).is_err());
}
