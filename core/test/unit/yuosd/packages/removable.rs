use super::*;

use crate::yuosd::dpkg_inventory::{MultiArch, State};
use crate::yuosd::package_needs::Component;

fn pkg(name: &str, arch: &str) -> Package {
    Package {
        name: name.into(),
        version: "1".into(),
        architecture: arch.into(),
        state: State::Installed,
        depends: vec![],
        pre_depends: vec![],
        provides: vec![],
        multi_arch: MultiArch::No,
    }
}

fn left_over(name: &str, arch: &str) -> Package {
    Package {
        state: State::ConfigFiles,
        ..pkg(name, arch)
    }
}

fn inventory(packages: Vec<Package>) -> Inventory {
    Inventory {
        essential: vec![false; packages.len()],
        packages,
        native: "amd64".into(),
    }
}

/// The state of every component is known.
fn known() -> Roots {
    Roots {
        components: Vec::new(),
        residual: Vec::new(),
    }
}

fn verdict(need: Need, ids: &[&str]) -> Verdict {
    Verdict {
        need,
        required_by: ids.iter().map(|id| (*id).into()).collect(),
    }
}

fn free(count: usize) -> Vec<Verdict> {
    vec![verdict(Need::Free, &[]); count]
}

fn answer(package: &str, reason: &str, required_by: &[&str]) -> Value {
    json!({
        "package": package, "removable": reason.is_empty(),
        "reason": reason, "required_by": required_by,
    })
}

fn all(expected: &[Value]) -> Value {
    json!({"packages": expected})
}

#[test]
fn what_the_desktop_needs_is_required_and_names_it() {
    let rows = inventory(vec![
        pkg("yuos-desktop", "amd64"),
        pkg("helium-bin", "amd64"),
        pkg("yuos-app-example", "all"),
    ]);
    let verdicts = [
        verdict(Need::Component, &[]),
        verdict(Need::Required, &["desktop", "yuos-app-browser"]),
        verdict(Need::Free, &[]),
    ];
    assert_eq!(
        answers(
            &["helium-bin", "yuos-desktop", "yuos-app-example"],
            Some(&rows),
            Some(&known()),
            &verdicts,
            &[],
        ),
        all(&[
            answer("helium-bin", "required", &["desktop", "yuos-app-browser"]),
            answer("yuos-desktop", "component", &[]),
            answer("yuos-app-example", "", &[]),
        ])
    );
}

#[test]
fn without_a_desktop_or_another_built_in_package_that_needs_it_helium_can_go() {
    let rows = inventory(vec![pkg("helium-bin", "amd64"), pkg("library", "amd64")]);
    let verdicts = [verdict(Need::Free, &[]), verdict(Need::Shared, &[])];
    assert_eq!(
        answers(
            &["helium-bin", "library"],
            Some(&rows),
            Some(&known()),
            &verdicts,
            &[]
        ),
        all(&[answer("helium-bin", "", &[]), answer("library", "", &[])])
    );
}

#[test]
fn a_missing_desktop_that_is_still_expected_keeps_what_is_on_record() {
    let rows = inventory(vec![pkg("helium-bin", "amd64")]);
    let roots = Roots {
        components: vec![Component {
            id: "desktop".into(),
            packages: vec!["yuos-desktop".into(), "yuos-desktop-ubuntu".into()],
            recorded: vec!["helium-bin".into()],
        }],
        residual: Vec::new(),
    };
    let verdicts = [verdict(Need::Required, &["desktop"])];
    assert_eq!(
        answers(&["helium-bin"], Some(&rows), Some(&roots), &verdicts, &[]),
        all(&[answer("helium-bin", "required", &["desktop"])])
    );
}

#[test]
fn an_unknown_component_makes_everything_installed_unknown() {
    let mut rows = inventory(vec![
        pkg("editor", "amd64"),
        pkg("base-files", "amd64"),
        left_over("old", "amd64"),
    ]);
    rows.essential[1] = true;
    let receipts = ["yuos-app-snapshot".to_string()];
    assert_eq!(
        answers(
            &[
                "editor",
                "base-files",
                "yuos-app-snapshot",
                "old",
                "nothing",
                "yuos-app-browser"
            ],
            Some(&rows),
            None,
            &free(3),
            &receipts,
        ),
        all(&[
            answer("editor", "unknown", &[]),
            answer("base-files", "unknown", &[]),
            answer("yuos-app-snapshot", "unknown", &[]),
            answer("old", "absent", &[]),
            answer("nothing", "absent", &[]),
            answer("yuos-app-browser", "component", &[]),
        ])
    );
}

#[test]
fn an_unreadable_dpkg_makes_everything_unknown() {
    let receipts = ["yuos-app-snapshot".to_string()];
    assert_eq!(
        answers(
            &["editor", "yuos-app-snapshot", "yuos-core"],
            None,
            Some(&known()),
            &[],
            &receipts,
        ),
        all(&[
            answer("editor", "unknown", &[]),
            answer("yuos-app-snapshot", "unknown", &[]),
            answer("yuos-core", "component", &[]),
        ])
    );
}

#[test]
fn a_closure_that_does_not_cover_every_row_is_unknown() {
    let rows = inventory(vec![pkg("editor", "amd64"), pkg("viewer", "amd64")]);
    for verdicts in [free(0), free(1), free(3)] {
        assert_eq!(
            answers(
                &["viewer", "nothing"],
                Some(&rows),
                Some(&known()),
                &verdicts,
                &[]
            ),
            all(&[
                answer("viewer", "unknown", &[]),
                answer("nothing", "absent", &[])
            ])
        );
    }
}

#[test]
fn an_app_installed_only_as_a_snapshot_can_go_unless_it_is_built_in() {
    let rows = inventory(vec![
        pkg("editor", "amd64"),
        left_over("yuos-app-old", "all"),
    ]);
    let receipts = [
        "yuos-app-snapshot".to_string(),
        "yuos-app-old".to_string(),
        "yuos-app-files".to_string(),
    ];
    assert_eq!(
        answers(
            &[
                "yuos-app-snapshot",
                "yuos-app-old",
                "yuos-app-files",
                "yuos-app-other"
            ],
            Some(&rows),
            Some(&known()),
            &free(2),
            &receipts,
        ),
        all(&[
            answer("yuos-app-snapshot", "", &[]),
            answer("yuos-app-old", "", &[]),
            answer("yuos-app-files", "component", &[]),
            answer("yuos-app-other", "absent", &[]),
        ])
    );
}

#[test]
fn the_reasons_are_tried_in_their_order() {
    let mut rows = inventory(vec![
        pkg("yuos-app-settings", "all"),
        left_over("gone", "amd64"),
        pkg("base-files", "amd64"),
        pkg("maybe", "amd64"),
        pkg("root", "amd64"),
        pkg("odd", "amd64"),
    ]);
    // Marked rows that are built in or gone are not called essential.
    rows.essential = vec![true, true, true, false, false, false];
    let verdicts = [
        verdict(Need::Component, &[]),
        verdict(Need::Absent, &[]),
        verdict(Need::Required, &["core"]),
        verdict(Need::Unknown, &["base", "desktop"]),
        verdict(Need::Component, &[]),
        verdict(Need::Absent, &[]),
    ];
    assert_eq!(
        answers(
            &[
                "yuos-app-settings",
                "gone",
                "base-files",
                "maybe",
                "root",
                "odd"
            ],
            Some(&rows),
            Some(&known()),
            &verdicts,
            &[],
        ),
        all(&[
            answer("yuos-app-settings", "component", &[]),
            answer("gone", "absent", &[]),
            answer("base-files", "essential", &[]),
            answer("maybe", "unknown", &["base", "desktop"]),
            answer("root", "component", &[]),
            answer("odd", "unknown", &[]),
        ])
    );
}

#[test]
fn a_name_matches_by_architecture() {
    let rows = inventory(vec![
        pkg("library", "i386"),
        pkg("library", "amd64"),
        pkg("tool", "all"),
        pkg("foreign", "arm64"),
        pkg("twice", "amd64"),
        pkg("twice", "all"),
    ]);
    let mut verdicts = free(6);
    verdicts[0] = verdict(Need::Required, &["desktop"]);
    assert_eq!(
        answers(
            &[
                "library",
                "library:i386",
                "library:amd64",
                "library:arm64",
                "tool",
                "tool:all",
                "foreign",
                "foreign:arm64",
                "twice",
                "twice:all",
            ],
            Some(&rows),
            Some(&known()),
            &verdicts,
            &[],
        ),
        all(&[
            answer("library", "", &[]),
            answer("library:i386", "required", &["desktop"]),
            answer("library:amd64", "", &[]),
            answer("library:arm64", "absent", &[]),
            answer("tool", "", &[]),
            answer("tool:all", "", &[]),
            answer("foreign", "absent", &[]),
            answer("foreign:arm64", "", &[]),
            answer("twice", "unknown", &[]),
            answer("twice:all", "", &[]),
        ])
    );
}

#[test]
fn what_a_retired_component_left_behind_is_not_installed() {
    let rows = inventory(vec![left_over("yuos-desktop", "amd64")]);
    let roots = Roots {
        components: Vec::new(),
        residual: vec!["yuos-desktop"],
    };
    assert_eq!(
        answers(
            &["yuos-desktop", "yuos-desktop:amd64", "yuos-desktop-ubuntu"],
            Some(&rows),
            Some(&roots),
            &free(1),
            &[],
        ),
        all(&[
            answer("yuos-desktop", "absent", &[]),
            answer("yuos-desktop:amd64", "absent", &[]),
            answer("yuos-desktop-ubuntu", "component", &[]),
        ])
    );
}

#[test]
fn every_name_is_answered_in_the_order_asked_even_twice() {
    let rows = inventory(vec![pkg("editor", "amd64")]);
    assert_eq!(
        answers(
            &["nothing", "editor", "nothing"],
            Some(&rows),
            Some(&known()),
            &free(1),
            &[]
        ),
        all(&[
            answer("nothing", "absent", &[]),
            answer("editor", "", &[]),
            answer("nothing", "absent", &[]),
        ])
    );
}

#[test]
fn the_format_adds_two_columns_that_parse_takes_off_again() {
    let format = format();
    assert!(format.starts_with("--showformat=${binary:Package}\\t"));
    assert!(format.ends_with("\\t${Multi-Arch}\\t${Essential}\\t${Protected}\\n"));
    assert_eq!(format.matches("\\n").count(), 1);

    let text = "base-files\t13\tamd64\tinstalled\t\tawk\t\t\tyes\t\n\
        guard\t1\tall\tinstalled\tbase-files\t\t\tforeign\tno\tyes\n\
        editor\t1\tamd64\tinstalled\t\t\t\t\t\t\n\
        old\t1\tamd64\tconfig-files\t\t\t\t\tno\t\n";
    let read = parse(text, "amd64".into()).unwrap();
    let names: Vec<&str> = read.packages.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["base-files", "guard", "editor", "old"]);
    assert_eq!(read.essential, [true, true, false, false]);
    assert_eq!(read.native, "amd64");
    assert_eq!(read.packages[0].pre_depends.len(), 1);
    assert_eq!(read.packages[1].multi_arch, MultiArch::Foreign);
    assert_eq!(read.packages[3].state, State::ConfigFiles);
}

#[test]
fn anything_but_a_complete_inventory_is_not_read() {
    for text in [
        "",
        "editor\t1\tamd64\tinstalled\t\t\t\t\t\t",
        "editor\t1\tamd64\tinstalled\t\t\t\t\tmaybe\t\n",
        "editor\t1\tamd64\tinstalled\t\t\t\t\t\ttrue\n",
        "editor\t1\tamd64\tinstalled\t\t\t\t\n",
        "editor\t1\tamd64\tbroken\t\t\t\t\t\t\n",
        "editor\tyes\n",
        "\n",
    ] {
        assert!(parse(text, "amd64".into()).is_none(), "{text:?}");
    }
}

#[test]
fn a_snapshot_answers_only_for_this_machine() {
    let receipts = ["yuos-app-snapshot".to_string()];
    assert_eq!(
        answers(
            &[
                "yuos-app-snapshot:arm64",
                "yuos-app-snapshot:amd64",
                "yuos-app-snapshot"
            ],
            Some(&inventory(vec![])),
            Some(&known()),
            &[],
            &receipts,
        ),
        all(&[
            answer("yuos-app-snapshot:arm64", "absent", &[]),
            answer("yuos-app-snapshot:amd64", "", &[]),
            answer("yuos-app-snapshot", "", &[]),
        ])
    );
}

/// From the text of dpkg to the answers, through the real closure.
#[test]
fn helium_stays_while_the_desktop_belongs_to_this_machine() {
    let row = |name: &str, state: &str, depends: &str| {
        format!("{name}\t1\tamd64\t{state}\t{depends}\t\t\t\tno\t\n")
    };
    let component = |id: &str, package: &str, recorded: &[&str]| Component {
        id: id.into(),
        packages: vec![package.into()],
        recorded: recorded.iter().map(|name| (*name).into()).collect(),
    };
    let base = row("yuos-core", "installed", "")
        + &row("helium-bin", "installed", "libc6")
        + &row("libc6", "installed", "")
        + &row("editor", "installed", "libc6");
    let ask = |desktop: &str, components: Vec<Component>| {
        let found = parse(&(base.clone() + desktop), "amd64".into()).unwrap();
        let roots = Roots {
            components,
            residual: Vec::new(),
        };
        let verdicts =
            crate::yuosd::package_needs::needs(&found.packages, &roots.components, &found.native);
        answers(
            &["helium-bin", "editor", "yuos-desktop"],
            Some(&found),
            Some(&roots),
            &verdicts,
            &[],
        )
    };
    let core = || component("core", "yuos-core", &[]);
    let kept = all(&[
        answer("helium-bin", "required", &["desktop"]),
        answer("editor", "", &[]),
        answer("yuos-desktop", "component", &[]),
    ]);

    let healthy = row("yuos-desktop", "installed", "helium-bin");
    let desktop = component("desktop", "yuos-desktop", &[]);
    assert_eq!(ask(&healthy, vec![core(), desktop]), kept);

    // Damaged or missing, the dependencies on record still hold.
    let recorded = || component("desktop", "yuos-desktop", &["helium-bin"]);
    let damaged = row("yuos-desktop", "half-installed", "");
    assert_eq!(ask(&damaged, vec![core(), recorded()]), kept);
    assert_eq!(ask("", vec![core(), recorded()]), kept);

    // Without a desktop nothing keeps it.
    assert_eq!(
        ask("", vec![core()]),
        all(&[
            answer("helium-bin", "", &[]),
            answer("editor", "", &[]),
            answer("yuos-desktop", "component", &[]),
        ])
    );
}
