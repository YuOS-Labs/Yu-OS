use super::*;

const STATES: [(&str, State); 8] = [
    ("installed", State::Installed),
    ("half-installed", State::HalfInstalled),
    ("unpacked", State::Unpacked),
    ("half-configured", State::HalfConfigured),
    ("triggers-awaited", State::TriggersAwaited),
    ("triggers-pending", State::TriggersPending),
    ("config-files", State::ConfigFiles),
    ("not-installed", State::NotInstalled),
];

/// One row from its eight columns.
fn line(columns: [&str; 8]) -> String {
    columns.join("\t") + "\n"
}

fn plain(name: &str) -> String {
    line([name, "1.0", "amd64", "installed", "", "", "", ""])
}

fn package(name: &str) -> Package {
    Package {
        name: name.into(),
        version: "1.0".into(),
        architecture: "amd64".into(),
        state: State::Installed,
        depends: vec![],
        pre_depends: vec![],
        provides: vec![],
        multi_arch: MultiArch::No,
    }
}

fn target(name: &str) -> Target {
    Target {
        name: name.into(),
        architecture: None,
        version: None,
    }
}

fn qualified(name: &str, architecture: &str) -> Target {
    Target {
        architecture: Some(architecture.into()),
        ..target(name)
    }
}

fn versioned(name: &str, comparison: Comparison, version: &str) -> Target {
    Target {
        version: Some((comparison, version.into())),
        ..target(name)
    }
}

fn any_of(alternatives: Vec<Target>) -> Relation {
    Relation { alternatives }
}

fn provided(name: &str, version: Option<&str>) -> Provided {
    Provided {
        name: name.into(),
        version: version.map(Into::into),
    }
}

fn accepts(data: &str, expected: Vec<Package>) {
    assert_eq!(parse(data.as_bytes()), Ok(expected), "{data:?}");
}

/// The bad row follows a good one, so the error has to name row 2.
fn rejects_row(bad: &str) {
    let data = plain("first") + bad;
    match parse(data.as_bytes()) {
        Ok(packages) => panic!("accepted {bad:?} as {packages:?}"),
        Err(error) => assert!(error.contains('2'), "no row number for {bad:?}: {error}"),
    }
}

/// Depends and Pre-Depends follow the same grammar; each is filled alone.
fn relation_field_accepts(field: &str, expected: Vec<Relation>) {
    let mut wanted = package("pkg");
    wanted.depends = expected.clone();
    let data = line(["pkg", "1.0", "amd64", "installed", field, "", "", ""]);
    accepts(&data, vec![wanted]);
    let mut wanted = package("pkg");
    wanted.pre_depends = expected;
    let data = line(["pkg", "1.0", "amd64", "installed", "", field, "", ""]);
    accepts(&data, vec![wanted]);
}

fn relation_field_rejects(field: &str) {
    rejects_row(&line([
        "pkg",
        "1.0",
        "amd64",
        "installed",
        field,
        "",
        "",
        "",
    ]));
    rejects_row(&line([
        "pkg",
        "1.0",
        "amd64",
        "installed",
        "",
        field,
        "",
        "",
    ]));
}

fn provides_row(field: &str) -> String {
    line(["pkg", "1.0", "amd64", "installed", "", "", field, ""])
}

#[test]
fn reads_the_format_the_impact_query_prints() {
    assert_eq!(
        FORMAT,
        "--showformat=${binary:Package}\\t${Version}\\t${Architecture}\\t${db:Status-Status}\\t${Depends}\\t${Pre-Depends}\\t${Provides}\\t${Multi-Arch}\\n"
    );
    assert_eq!(MAX_BYTES, 16 * 1024 * 1024);
    assert_eq!(MAX_ROWS, 8192);
    let data = line([
        "libfoo:arm64",
        "2:1.5~rc1-3",
        "arm64",
        "unpacked",
        "libbar",
        "libbaz",
        "virtual",
        "same",
    ]);
    let expected = Package {
        name: "libfoo".into(),
        version: "2:1.5~rc1-3".into(),
        architecture: "arm64".into(),
        state: State::Unpacked,
        depends: vec![any_of(vec![target("libbar")])],
        pre_depends: vec![any_of(vec![target("libbaz")])],
        provides: vec![provided("virtual", None)],
        multi_arch: MultiArch::Same,
    };
    accepts(&data, vec![expected]);
}

#[test]
fn keeps_every_row_in_input_order() {
    let data = plain("zeta")
        + &line(["gone", "", "amd64", "config-files", "", "", "", ""])
        + &line(["never", "", "", "not-installed", "", "", "", ""])
        + &plain("alpha");
    let mut gone = package("gone");
    gone.version = String::new();
    gone.state = State::ConfigFiles;
    let mut never = package("never");
    never.version = String::new();
    never.architecture = String::new();
    never.state = State::NotInstalled;
    accepts(&data, vec![package("zeta"), gone, never, package("alpha")]);
}

#[test]
fn rejects_incomplete_or_foreign_bytes() {
    let good = plain("aa") + &plain("bb");
    accepts(&good, vec![package("aa"), package("bb")]);
    assert!(parse(b"").is_err());
    assert!(parse(b"\n").is_err());
    assert!(parse(good.strip_suffix('\n').unwrap().as_bytes()).is_err());
    assert!(parse(b"aa\t1\xff\tamd64\tinstalled\t\t\t\t\n").is_err());
    // The version column has no other rule, so only the byte check can refuse these.
    for control in ['\0', '\r', '\u{b}', '\u{1b}', '\u{7f}', '\u{85}'] {
        let version = format!("1{control}0");
        let data = line(["aa", &version, "amd64", "installed", "", "", "", ""]);
        assert!(parse(data.as_bytes()).is_err(), "{control:?}");
    }
    assert!(parse(good.replace('\n', "\r\n").as_bytes()).is_err());
    let mut unicode = package("aa");
    unicode.version = "1é0".into();
    accepts(
        &line(["aa", "1é0", "amd64", "installed", "", "", "", ""]),
        vec![unicode],
    );
}

#[test]
fn rejects_blank_rows_and_other_column_counts() {
    accepts(&plain("aa"), vec![package("aa")]);
    for data in [
        format!("\n{}", plain("aa")),
        format!("{}\n", plain("aa")),
        format!("{}\n{}", plain("aa"), plain("bb")),
    ] {
        assert!(parse(data.as_bytes()).is_err(), "{data:?}");
    }
    rejects_row("\n");
    rejects_row("aa\t1.0\tamd64\tinstalled\t\t\t\n");
    rejects_row("aa\t1.0\tamd64\tinstalled\t\t\t\t\t\n");
}

#[test]
fn accepts_exactly_the_row_limit() {
    let names: Vec<String> = (0..MAX_ROWS).map(|index| format!("p{index}")).collect();
    let mut data: String = names.iter().map(|name| plain(name)).collect();
    let expected: Vec<Package> = names.iter().map(|name| package(name)).collect();
    assert!(parse(data.as_bytes()) == Ok(expected), "at the row limit");
    data += &plain("over");
    assert!(parse(data.as_bytes()).is_err());
}

#[test]
fn accepts_exactly_the_byte_limit() {
    let sized = |length: usize| {
        let empty = line(["aa", "1.0", "amd64", "installed", "", "", "", ""]);
        let name = "x".repeat(length - empty.len());
        let data = line(["aa", "1.0", "amd64", "installed", &name, "", "", ""]);
        assert_eq!(data.len(), length);
        (name, data)
    };
    let (name, data) = sized(MAX_BYTES);
    let mut expected = package("aa");
    expected.depends = vec![any_of(vec![target(&name)])];
    assert!(
        parse(data.as_bytes()) == Ok(vec![expected]),
        "at the byte limit"
    );
    assert!(parse(sized(MAX_BYTES + 1).1.as_bytes()).is_err());
}

#[test]
fn errors_name_the_row_and_rule_but_no_content() {
    let before: String = (0..36).map(|index| plain(&format!("p{index}"))).collect();
    accepts(&plain("zqxpkg"), vec![package("zqxpkg")]);
    let row = |name, arch, state, depends, provides, multi| {
        line([name, "zqxver", arch, state, depends, "", provides, multi])
    };
    let good = ("zqxpkg", "zqxarch", "installed", "zqxdep", "zqxprov", "no");
    let (name, arch, state, depends, provides, multi) = good;
    let bad = [
        row("zqx/pkg", arch, state, depends, provides, multi),
        row("zqxpkg:zqxother", arch, state, depends, provides, multi),
        row(name, "ZQXARCH", state, depends, provides, multi),
        row(name, arch, "zqxstate", depends, provides, multi),
        row(name, arch, state, "zqxdep |", provides, multi),
        row(name, arch, state, depends, "zqxprov (>= 7)", multi),
        row(name, arch, state, depends, provides, "zqxmulti"),
        "zqxpkg\tzqxver\tzqxarch\n".into(),
        row(name, arch, state, depends, provides, multi).repeat(2),
    ];
    let mut messages = Vec::new();
    for (index, bad) in bad.iter().enumerate() {
        let data = before.clone() + bad;
        let error = parse(data.as_bytes()).unwrap_err();
        // The last case is a duplicate: its second copy is row 38.
        let number = if index == 8 { "38" } else { "37" };
        assert!(error.contains(number), "{bad:?}: {error}");
        assert!(!error.to_lowercase().contains("zqx"), "{error}");
        messages.push(error);
    }
    // Different rules on the same row cannot read the same.
    for (first, second) in [(0, 3), (2, 6), (3, 4), (3, 7)] {
        assert_ne!(messages[first], messages[second]);
    }
    let later = before + &plain("extra") + "\n";
    assert!(parse(later.as_bytes()).unwrap_err().contains("38"));
}

#[test]
fn validates_package_names_and_suffixes() {
    for name in ["a", "0ad", "Upper_Case", "g++", "lib.so-1_2"] {
        accepts(&plain(name), vec![package(name)]);
    }
    accepts(&plain("aa:amd64"), vec![package("aa")]);
    for name in [
        "",
        "+aa",
        "-aa",
        ".aa",
        "_aa",
        "a a",
        "a/a",
        "a~a",
        "é",
        "aé",
        "aa:",
        "aa:arm64",
        "aa:amd64:amd64",
        ":amd64",
    ] {
        rejects_row(&plain(name));
    }
    rejects_row(&line(["aa:", "", "", "not-installed", "", "", "", ""]));
    rejects_row(&line(["aa:amd64", "", "", "not-installed", "", "", "", ""]));
}

#[test]
fn maps_each_state_and_reports_presence() {
    for (text, state) in STATES {
        let mut expected = package("aa");
        expected.state = state;
        let data = line(["aa", "1.0", "amd64", text, "", "", "", ""]);
        accepts(&data, vec![expected]);
        let absent = matches!(state, State::ConfigFiles | State::NotInstalled);
        assert_eq!(state.present(), !absent, "{text}");
    }
    for text in ["", "Installed", "installed ", "removed", "half_installed"] {
        rejects_row(&line(["aa", "1.0", "amd64", text, "", "", "", ""]));
    }
}

#[test]
fn requires_version_and_architecture_by_state() {
    for (text, state) in STATES {
        for (version, architecture) in [("1.0", "amd64"), ("", "amd64"), ("1.0", ""), ("", "")] {
            let data = line(["aa", version, architecture, text, "", "", "", ""]);
            let allowed = match state {
                State::NotInstalled => true,
                State::ConfigFiles => !architecture.is_empty(),
                _ => !version.is_empty() && !architecture.is_empty(),
            };
            if allowed {
                let mut expected = package("aa");
                expected.state = state;
                expected.version = version.into();
                expected.architecture = architecture.into();
                accepts(&data, vec![expected]);
            } else {
                rejects_row(&data);
            }
        }
    }
}

#[test]
fn validates_the_architecture_column() {
    for architecture in ["all", "arm64", "kfreebsd-amd64", "x32"] {
        let mut expected = package("aa");
        expected.architecture = architecture.into();
        let data = line(["aa", "1.0", architecture, "installed", "", "", "", ""]);
        accepts(&data, vec![expected]);
    }
    for architecture in ["AMD64", "-amd64", "amd_64", "amd.64", "amd 64", "amd64+"] {
        for state in ["installed", "not-installed"] {
            rejects_row(&line(["aa", "1.0", architecture, state, "", "", "", ""]));
        }
    }
}

#[test]
fn maps_multi_arch_values() {
    for (text, multi_arch) in [
        ("", MultiArch::No),
        ("no", MultiArch::No),
        ("same", MultiArch::Same),
        ("foreign", MultiArch::Foreign),
        ("allowed", MultiArch::Allowed),
    ] {
        let mut expected = package("aa");
        expected.multi_arch = multi_arch;
        let data = line(["aa", "1.0", "amd64", "installed", "", "", "", text]);
        accepts(&data, vec![expected]);
    }
    for text in ["yes", "Same", "foreign ", "none"] {
        rejects_row(&line(["aa", "1.0", "amd64", "installed", "", "", "", text]));
    }
}

#[test]
fn distinguishes_packages_by_name_and_architecture() {
    let other = line(["aa", "2.0", "arm64", "installed", "", "", "", ""]);
    let mut second = package("aa");
    second.version = "2.0".into();
    second.architecture = "arm64".into();
    accepts(&(plain("aa") + &other), vec![package("aa"), second]);
    rejects_row(&plain("first"));
    rejects_row(&plain("first:amd64"));
    rejects_row(&line(["first", "2.0", "amd64", "unpacked", "", "", "", ""]));
    let never = line(["never", "", "", "not-installed", "", "", "", ""]);
    let data = never.repeat(2);
    assert!(parse(data.as_bytes()).is_err());
}

#[test]
fn keeps_relations_and_alternatives_in_order() {
    relation_field_accepts("", vec![]);
    relation_field_accepts(
        "zz, libx++ | libfoo.1|0ad ,aa, zz",
        vec![
            any_of(vec![target("zz")]),
            any_of(vec![target("libx++"), target("libfoo.1"), target("0ad")]),
            any_of(vec![target("aa")]),
            any_of(vec![target("zz")]),
        ],
    );
    // The names follow the rule of the first column.
    relation_field_accepts("Upper_Case", vec![any_of(vec![target("Upper_Case")])]);
    for field in [
        " ", ",", "|", ",aa", "aa,", "aa,,bb", "aa, ,bb", "|aa", "aa |", "aa || bb", "aa |, bb",
        "%aa", "aa | %bb", "-aa", "aa bb",
    ] {
        relation_field_rejects(field);
    }
}

#[test]
fn reads_every_comparison_whatever_the_spacing() {
    for (operator, comparison) in [
        ("<<", Comparison::Earlier),
        ("<=", Comparison::EarlierEqual),
        ("=", Comparison::Equal),
        (">=", Comparison::LaterEqual),
        (">>", Comparison::Later),
    ] {
        let expected = vec![any_of(vec![versioned("aa", comparison, "1:2.0~rc-1")])];
        for field in [
            format!("aa ({operator} 1:2.0~rc-1)"),
            format!("aa({operator}1:2.0~rc-1)"),
            format!("  aa   (  {operator}   1:2.0~rc-1  )  "),
        ] {
            relation_field_accepts(&field, expected.clone());
        }
    }
    for field in [
        "aa (< 1)",
        "aa (> 1)",
        "aa (== 1)",
        "aa (!= 1)",
        "aa (1)",
        "aa ()",
        "aa (>=)",
        "aa (= )",
        "aa (>= 1",
        "aa >= 1)",
        "aa (>= 1))",
        "aa ((>= 1)",
        "aa (>= 1) bb",
        "aa (>= 1) (<< 2)",
        "aa (>= 1 2)",
        "aa (>= x:1)",
        "aa (>= 1-)",
        "(>= 1)",
    ] {
        relation_field_rejects(field);
    }
}

#[test]
fn keeps_architecture_qualifiers_and_rejects_build_restrictions() {
    let mut both = versioned("cc", Comparison::LaterEqual, "2");
    both.architecture = Some("arm64".into());
    relation_field_accepts(
        "aa:any | bb:native, cc:arm64 (>= 2)",
        vec![
            any_of(vec![qualified("aa", "any"), qualified("bb", "native")]),
            any_of(vec![both]),
        ],
    );
    for field in [
        "aa:",
        "aa: (>= 1)",
        ":any",
        "aa:any:any",
        "aa:AMD64",
        "aa:-any",
        "aa [amd64]",
        "aa [!arm64]",
        "aa (>= 1) [amd64]",
        "aa <!nocheck>",
        "aa (>= 1) <stage1>",
        "bb | aa <cross>",
    ] {
        relation_field_rejects(field);
    }
}

#[test]
fn reads_provides_with_exact_versions_only() {
    let mut expected = package("pkg");
    expected.provides = vec![
        provided("zz", None),
        provided("aa", Some("1:2-3")),
        provided("bb", None),
        provided("cc", Some("4")),
    ];
    let field = "zz, aa(=1:2-3) ,bb:any, cc:arm64  (  =  4  )";
    accepts(&provides_row(field), vec![expected]);
    for field in [
        "aa | bb",
        "aa (<< 1)",
        "aa (<= 1)",
        "aa (>= 1)",
        "aa (>> 1)",
        "aa (< 1)",
        "aa (= )",
        "aa (= 1",
        "aa (= 1) bb",
        "aa:",
        "aa [amd64]",
        "aa <!nocheck>",
        "aa,",
        "aa,,bb",
        ",aa",
        "%aa",
    ] {
        rejects_row(&provides_row(field));
    }
}

#[test]
fn keeps_pre_depends_apart_from_depends() {
    let data = line([
        "pkg",
        "1.0",
        "amd64",
        "installed",
        "shared (>= 2), only-depends",
        "shared, only-pre",
        "",
        "",
    ]);
    let mut expected = package("pkg");
    expected.depends = vec![
        any_of(vec![versioned("shared", Comparison::LaterEqual, "2")]),
        any_of(vec![target("only-depends")]),
    ];
    expected.pre_depends = vec![
        any_of(vec![target("shared")]),
        any_of(vec![target("only-pre")]),
    ];
    accepts(&data, vec![expected]);
}

#[test]
fn caps_the_targets_of_the_whole_inventory() {
    assert_eq!(MAX_TARGETS, 262_144);
    let list = |count: usize, separator: &str| vec!["zqx"; count].join(separator);
    let quarter = MAX_TARGETS / 4;
    let row = |name, depends: &str, pre_depends: &str, provides: &str| {
        line([
            name,
            "1.0",
            "amd64",
            "installed",
            depends,
            pre_depends,
            provides,
            "",
        ])
    };
    let half = row("one", &list(quarter, ","), &list(quarter, " | "), "");
    let mut one = package("one");
    one.depends = vec![any_of(vec![target("zqx")]); quarter];
    one.pre_depends = vec![any_of(vec![target("zqx"); quarter])];

    // Every field, every row and every alternative counts, also when a state is not present.
    let rest = row("two", &list(quarter, ","), "", &list(quarter, ","));
    let mut two = package("two");
    two.depends = vec![any_of(vec![target("zqx")]); quarter];
    two.provides = vec![provided("zqx", None); quarter];
    let data = half.clone() + &rest + &plain("three");
    assert!(
        parse(data.as_bytes()) == Ok(vec![one, two, package("three")]),
        "at the target limit"
    );
    for (depends, pre_depends, provides) in [("zqx", "", ""), ("", "zqx", ""), ("", "", "zqx")] {
        let over = row("three", depends, pre_depends, provides);
        for over in [over.clone(), over.replace("installed", "config-files")] {
            let error =
                parse((half.clone() + &rest + &over + &plain("four")).as_bytes()).unwrap_err();
            assert!(error.contains("row 3"), "{error}");
            assert!(error.contains(&MAX_TARGETS.to_string()), "{error}");
            assert!(!error.contains("zqx"), "{error}");
        }
    }

    // One field alone, as an alternative or as an item.
    for separator in [",", "|"] {
        let data = row("one", &list(MAX_TARGETS, separator), "", "");
        assert!(parse(data.as_bytes()).is_ok(), "{separator}");
        let data = row("one", &list(MAX_TARGETS + 1, separator), "", "");
        let error = parse(data.as_bytes()).unwrap_err();
        assert!(error.contains("row 1"), "{error}");
        assert!(error.contains(&MAX_TARGETS.to_string()), "{error}");
    }
}
