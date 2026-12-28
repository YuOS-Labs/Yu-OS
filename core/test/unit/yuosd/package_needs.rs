use super::*;

use super::super::dpkg_inventory::{Comparison, MultiArch, Provided, Relation, State, Target};
use Need::{Absent, Free, Required, Shared, Unknown};

const ABSENT_STATES: [State; 2] = [State::ConfigFiles, State::NotInstalled];
const DAMAGED_STATES: [State; 5] = [
    State::HalfInstalled,
    State::Unpacked,
    State::HalfConfigured,
    State::TriggersAwaited,
    State::TriggersPending,
];

fn library_candidate(arch: &str, state: State, virtual_match: bool) -> Package {
    let mut row = if virtual_match {
        offers(pkg("provider", arch), "library", None)
    } else {
        pkg("library", arch)
    };
    row.state = state;
    row
}

#[test]
fn recorded_counts_only_present_rows_across_match_kinds() {
    for state in ABSENT_STATES {
        for present_virtual in [false, true] {
            for absent_virtual in [false, true] {
                let live = requires(
                    library_candidate("amd64", State::Installed, present_virtual),
                    &["leaf"],
                );
                let residue = library_candidate("arm64", state, absent_virtual);
                check(
                    &[residue, live, pkg("leaf", "amd64")],
                    &[component("desktop", &[], &["library"])],
                    &[
                        (Absent, &[]),
                        (Required, &["desktop"]),
                        (Required, &["desktop"]),
                    ],
                );
            }
        }
    }
}

#[test]
fn recorded_follows_each_damaged_candidate_and_counts_it_as_an_alternative() {
    for state in DAMAGED_STATES {
        for virtual_match in [false, true] {
            let damaged = requires(library_candidate("amd64", state, virtual_match), &["leaf"]);
            let leaf = pkg("leaf", "amd64");
            let comps = [component("desktop", &[], &["library"])];
            check(
                &[damaged.clone(), leaf.clone()],
                &comps,
                &[(Required, &["desktop"]), (Required, &["desktop"])],
            );
            check(
                &[
                    damaged,
                    leaf,
                    library_candidate("arm64", State::Installed, virtual_match),
                ],
                &comps,
                &[(Unknown, &["desktop"][..]); 3],
            );
        }
    }
}

#[test]
fn component_membership_excludes_absent_same_name_rows() {
    for state in ABSENT_STATES {
        let mut residue = requires(pkg("root", "arm64"), &["outside"]);
        residue.state = state;
        check(
            &[
                residue,
                requires(pkg("root", "amd64"), &["leaf"]),
                pkg("leaf", "amd64"),
                pkg("outside", "arm64"),
            ],
            &[desktop()],
            &[
                (Absent, &[]),
                (Need::Component, &[]),
                (Required, &["desktop"]),
                (Free, &[]),
            ],
        );
    }
}

#[test]
fn ordinary_dependencies_exclude_absent_candidates_for_closure_and_shared() {
    for state in ABSENT_STATES {
        for virtual_match in [false, true] {
            let rows = [
                requires(pkg("root", "amd64"), &["library", "missing"]),
                library_candidate("all", state, virtual_match),
                library_candidate("amd64", State::Installed, false),
            ];
            check(
                &rows,
                &[desktop()],
                &[
                    (Need::Component, &[]),
                    (Absent, &[]),
                    (Required, &["desktop"]),
                ],
            );
            check(&rows, &[], &[(Free, &[]), (Absent, &[]), (Shared, &[])]);
        }
    }
}

#[test]
fn ordinary_dependencies_treat_each_damaged_candidate_like_an_installed_one() {
    for state in DAMAGED_STATES {
        for (virtual_match, pre) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut root = requires(pkg("root", "amd64"), &["library"]);
            if pre {
                root.pre_depends = std::mem::take(&mut root.depends);
            }
            let damaged = requires(library_candidate("all", state, virtual_match), &["leaf"]);
            let leaf = pkg("leaf", "amd64");
            // The only candidate: certain, and followed.
            let alone = [root.clone(), damaged.clone(), leaf.clone()];
            // Beside an installed one, and beside another damaged one: possible, and followed.
            let beside = |other: State| {
                [
                    root.clone(),
                    damaged.clone(),
                    leaf.clone(),
                    library_candidate("amd64", other, virtual_match),
                ]
            };
            let certain = (Required, &["desktop"][..]);
            let possible = (Unknown, &["desktop"][..]);
            let member = (Need::Component, &[][..]);
            check(&alone, &[desktop()], &[member, certain, certain]);
            check(&alone, &[], &[(Free, &[]), (Shared, &[]), (Shared, &[])]);
            for other in [State::Installed, state] {
                check(
                    &beside(other),
                    &[desktop()],
                    &[member, possible, possible, possible],
                );
                check(
                    &beside(other),
                    &[],
                    &[(Free, &[]), (Shared, &[]), (Shared, &[]), (Shared, &[])],
                );
            }
        }
    }
}

#[test]
fn every_damaged_requester_can_satisfy_its_own_relation() {
    for state in DAMAGED_STATES {
        for virtual_match in [false, true] {
            let mut row = library_candidate("amd64", state, virtual_match);
            row.depends = vec![Relation {
                alternatives: vec![
                    target("backup", None, false),
                    target("library", None, false),
                ],
            }];
            let comps = [component("desktop", &[&row.name], &[])];
            let rows = [row, pkg("backup", "amd64")];
            check(&rows, &comps, &[(Need::Component, &[]), (Free, &[])]);
            check(&rows, &[], &[(Free, &[]), (Free, &[])]);
        }
    }
}

#[test]
fn repeating_a_recorded_name_does_not_change_certainty_or_attribution() {
    for virtual_match in [false, true] {
        let rows = [
            requires(
                library_candidate("amd64", State::Installed, virtual_match),
                &["leaf"],
            ),
            pkg("leaf", "amd64"),
        ];
        for names in [&["library"][..], &["library", "library"][..]] {
            check(
                &rows,
                &[component("desktop", &[], names)],
                &[(Required, &["desktop"][..]); 2],
            );
        }
    }
}

const ARCH_MODES: [MultiArch; 4] = [
    MultiArch::No,
    MultiArch::Same,
    MultiArch::Foreign,
    MultiArch::Allowed,
];

#[test]
fn self_satisfaction_uses_the_same_eligibility_as_other_rows() {
    // Columns give architecture eligibility for amd64, arm64, and all.
    let qualifiers = [
        (None, [true, true, true]),
        (Some("any"), [true, true, true]),
        (Some("native"), [true, false, true]),
        (Some("amd64"), [true, false, true]),
        (Some("arm64"), [false, true, true]),
    ];
    let matches = [
        ("self-versioned", Some("1"), [true, true]),
        ("self-unversioned", None, [true, false]),
        ("root", None, [true, true]),
        ("unrelated", None, [false, false]),
    ];
    for (arch_index, arch) in ["amd64", "arm64", "all"].into_iter().enumerate() {
        for (qualifier, eligible_arches) in qualifiers {
            for (name, provided_version, eligible_versions) in matches {
                for (version_index, versioned) in [false, true].into_iter().enumerate() {
                    for mode in ARCH_MODES {
                        let mut root = offers(
                            offers(pkg("root", arch), "self-versioned", Some("1")),
                            "self-unversioned",
                            None,
                        );
                        // The alternative comes first even when the second target satisfies itself.
                        root.multi_arch = mode;
                        root.depends = vec![Relation {
                            alternatives: vec![
                                target("backup", qualifier, versioned),
                                target(name, qualifier, versioned),
                            ],
                        }];
                        let mut backup = offers(pkg("fallback", "all"), "backup", Some("1"));
                        backup.multi_arch = mode;

                        let satisfied =
                            eligible_arches[arch_index] && eligible_versions[version_index];
                        let rows = [root, backup];
                        let case = (arch, qualifier, name, provided_version, versioned, mode);
                        let protected = if satisfied {
                            verdict(Free, &[])
                        } else {
                            verdict(Required, &["desktop"])
                        };
                        let shared = if satisfied { Free } else { Shared };
                        assert_eq!(
                            needs(&rows, &[desktop()], "amd64"),
                            [verdict(Need::Component, &[]), protected],
                            "{case:?} from component"
                        );
                        assert_eq!(
                            needs(&rows, &[], "amd64"),
                            [verdict(Free, &[]), verdict(shared, &[])],
                            "{case:?} from standalone package"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn same_name_on_another_architecture_is_a_distinct_provider() {
    for (source, other) in [("amd64", "arm64"), ("arm64", "amd64"), ("all", "arm64")] {
        for mode in ARCH_MODES {
            for versioned in [false, true] {
                let mut root = pkg("foo", source);
                let mut peer = pkg("foo", other);
                root.multi_arch = mode;
                peer.multi_arch = mode;
                for (qualifier, needed) in [
                    (None, false),
                    (Some("any"), false),
                    (Some("native"), source == "arm64"),
                    (Some(other), source != "all"),
                ] {
                    root.depends = vec![Relation {
                        alternatives: vec![target("foo", qualifier, versioned)],
                    }];
                    let rows = [root.clone(), peer.clone()];
                    assert_eq!(
                        needs(&rows, &[], "amd64"),
                        [
                            verdict(Free, &[]),
                            verdict(if needed { Shared } else { Free }, &[])
                        ],
                        "{source} -> {other}: {qualifier:?}, {versioned}, {mode:?}"
                    );
                    let mut seeded = rows;
                    seeded[0] = offers(seeded[0].clone(), "seed", None);
                    assert_eq!(
                        needs(&seeded, &[component("desktop", &[], &["seed"])], "amd64"),
                        [
                            verdict(Required, &["desktop"]),
                            if needed {
                                verdict(Required, &["desktop"])
                            } else {
                                verdict(Free, &[])
                            },
                        ],
                        "{source} -> {other}: {qualifier:?}, {versioned}, {mode:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn recorded_counts_rows_independently_of_match_kind_architecture_and_multi_arch() {
    for member_arch in ["amd64", "arm64", "all"] {
        for provider_arch in ["amd64", "arm64", "all"] {
            for mode in ARCH_MODES {
                for kind in ["real", "versioned", "unversioned", "real-and-provides"] {
                    let mut hit = match kind {
                        "real" => pkg("library", provider_arch),
                        "versioned" => offers(pkg("provider", provider_arch), "library", Some("1")),
                        "unversioned" => offers(pkg("provider", provider_arch), "library", None),
                        _ => offers(pkg("library", provider_arch), "library", Some("1")),
                    };
                    hit.multi_arch = mode;
                    let other_arch = if provider_arch == "amd64" {
                        "arm64"
                    } else {
                        "amd64"
                    };
                    let mut peer = pkg("library", other_arch);
                    peer.multi_arch = mode;
                    let root = pkg("root", member_arch);
                    for membership in [&["root"][..], &["missing"][..]] {
                        let comps = [component("desktop", membership, &["library"])];
                        let root_need = if membership == ["root"] {
                            Need::Component
                        } else {
                            Free
                        };
                        let case = (member_arch, provider_arch, mode, kind, membership);
                        assert_eq!(
                            needs(&[root.clone(), hit.clone()], &comps, "amd64"),
                            [verdict(root_need, &[]), verdict(Required, &["desktop"])],
                            "{case:?}, single row"
                        );
                        assert_eq!(
                            needs(&[root.clone(), hit.clone(), peer.clone()], &comps, "amd64"),
                            [
                                verdict(root_need, &[]),
                                verdict(Unknown, &["desktop"]),
                                verdict(Unknown, &["desktop"]),
                            ],
                            "{case:?}, two rows"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn mixed_version_provides_uses_all_entries_and_counts_a_row_once() {
    for versions in [[None, Some("1")], [Some("1"), None]] {
        let provider = offers(
            offers(pkg("provider", "amd64"), "library", versions[0]),
            "library",
            versions[1],
        );
        for versioned in [false, true] {
            let mut root = pkg("root", "amd64");
            root.depends = vec![Relation {
                alternatives: vec![target("library", None, versioned)],
            }];
            check(
                &[root, provider.clone(), pkg("unrelated", "amd64")],
                &[desktop()],
                &[
                    (Need::Component, &[]),
                    (Required, &["desktop"]),
                    (Free, &[]),
                ],
            );
            let mut self_provider = provider.clone();
            self_provider.depends = vec![Relation {
                alternatives: vec![target("library", None, versioned)],
            }];
            check(
                &[self_provider, pkg("library", "amd64")],
                &[component("desktop", &["provider"], &[])],
                &[(Need::Component, &[]), (Free, &[])],
            );
        }
    }
}

fn pkg(name: &str, arch: &str) -> Package {
    Package {
        name: name.into(),
        architecture: arch.into(),
        version: "1".into(),
        state: State::Installed,
        depends: vec![],
        pre_depends: vec![],
        provides: vec![],
        multi_arch: MultiArch::No,
    }
}

fn target(name: &str, arch: Option<&str>, versioned: bool) -> Target {
    Target {
        name: name.into(),
        architecture: arch.map(str::to_owned),
        version: versioned.then(|| (Comparison::Later, "99".into())),
    }
}

fn requires(mut package: Package, names: &[&str]) -> Package {
    package.depends.extend(names.iter().map(|name| Relation {
        alternatives: vec![target(name, None, false)],
    }));
    package
}

fn offers(mut package: Package, name: &str, version: Option<&str>) -> Package {
    package.provides.push(Provided {
        name: name.into(),
        version: version.map(str::to_owned),
    });
    package
}

fn component(id: &str, packages: &[&str], recorded: &[&str]) -> Component {
    Component {
        id: id.into(),
        packages: packages.iter().map(|s| (*s).into()).collect(),
        recorded: recorded.iter().map(|s| (*s).into()).collect(),
    }
}

fn verdict(need: Need, ids: &[&str]) -> Verdict {
    Verdict {
        need,
        required_by: ids.iter().map(|s| (*s).into()).collect(),
    }
}

fn check(packages: &[Package], components: &[Component], expected: &[(Need, &[&str])]) {
    check_native(packages, components, "amd64", expected);
}

fn check_native(
    packages: &[Package],
    components: &[Component],
    native: &str,
    expected: &[(Need, &[&str])],
) {
    let actual = needs(packages, components, native);
    assert_eq!(packages.len(), expected.len());
    assert_eq!(actual.len(), expected.len());
    for (index, ((actual, &(need, ids)), package)) in
        actual.iter().zip(expected).zip(packages).enumerate()
    {
        assert_eq!(
            *actual,
            verdict(need, ids),
            "row {index} ({}:{})",
            package.name,
            package.architecture
        );
    }
}

#[test]
fn supplied_native_architecture_controls_both_native_lookups() {
    let mut root = requires(pkg("root", "all"), &["implicit"]);
    root.pre_depends.push(Relation {
        alternatives: vec![target("explicit", Some("native"), false)],
    });
    check_native(
        &[
            root,
            pkg("implicit", "amd64"),
            pkg("implicit", "arm64"),
            pkg("explicit", "amd64"),
            pkg("explicit", "arm64"),
        ],
        &[desktop()],
        "arm64",
        &[
            (Need::Component, &[]),
            (Free, &[]),
            (Required, &["desktop"]),
            (Free, &[]),
            (Required, &["desktop"]),
        ],
    );
}

#[test]
fn recorded_match_can_overlap_membership_without_suppressing_an_alternative() {
    check(
        &[
            requires(pkg("root", "amd64"), &["leaf"]),
            requires(offers(pkg("provider", "arm64"), "root", None), &["tail"]),
            pkg("leaf", "amd64"),
            pkg("tail", "arm64"),
        ],
        &[
            component("zeta", &["root"], &["root"]),
            component("alpha", &["root"], &[]),
            component("missing", &[], &["root"]),
        ],
        &[
            (Need::Component, &["missing"]),
            (Unknown, &["missing", "zeta"]),
            (Required, &["alpha", "missing", "zeta"]),
            (Unknown, &["missing", "zeta"]),
        ],
    );
}

fn desktop() -> Component {
    component("desktop", &["root"], &[])
}

#[test]
fn empty_inventory_and_input_row_order() {
    let comp = desktop();
    assert_eq!(needs(&[], std::slice::from_ref(&comp), "amd64"), vec![]);
    check(
        &[
            pkg("z-lib", "amd64"),
            pkg("a-unused", "amd64"),
            requires(pkg("root", "amd64"), &["z-lib", "missing"]),
        ],
        &[comp],
        &[
            (Required, &["desktop"]),
            (Free, &[]),
            (Need::Component, &[]),
        ],
    );
}

#[test]
fn absent_rows_are_neither_sources_nor_candidates() {
    for state in [State::ConfigFiles, State::NotInstalled] {
        let mut absent = offers(
            requires(pkg("residue", "amd64"), &["unused"]),
            "virtual-lib",
            None,
        );
        absent.pre_depends = absent.depends.clone();
        absent.state = state;
        let candidate = offers(pkg("provider", "amd64"), "virtual-lib", None);
        let mut native = pkg("lib", "amd64");
        native.state = state;
        check(
            &[
                requires(pkg("root", "amd64"), &["virtual-lib", "lib"]),
                absent,
                candidate,
                native,
                pkg("unused", "amd64"),
            ],
            &[component(
                "desktop",
                &["root", "residue"],
                &["residue", "lib"],
            )],
            &[
                (Need::Component, &[]),
                (Absent, &[]),
                (Required, &["desktop"]),
                (Absent, &[]),
                (Free, &[]),
            ],
        );
    }
}

#[test]
fn damaged_states_count_as_roots_candidates_and_dependency_sources() {
    for state in [
        State::HalfInstalled,
        State::Unpacked,
        State::HalfConfigured,
        State::TriggersAwaited,
        State::TriggersPending,
    ] {
        let mut root = requires(pkg("root", "amd64"), &["bridge"]);
        let mut bridge = requires(pkg("bridge", "amd64"), &["leaf"]);
        let mut outsider = requires(pkg("outsider", "amd64"), &["outside-leaf"]);
        root.state = state;
        bridge.state = state;
        outsider.state = state;
        check(
            &[
                root,
                bridge,
                pkg("leaf", "amd64"),
                outsider,
                pkg("outside-leaf", "amd64"),
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (Required, &["desktop"]),
                (Required, &["desktop"]),
                (Free, &[]),
                (Shared, &[]),
            ],
        );
    }
}

#[test]
fn depends_and_pre_depends_keep_each_relation_independent() {
    let mut root = requires(pkg("root", "amd64"), &["a", "missing", "b"]);
    root.pre_depends = requires(pkg("unused", "amd64"), &["c", "d"]).depends;
    root.pre_depends.push(Relation {
        alternatives: vec![target("e", None, false), target("f", None, false)],
    });
    check(
        &[
            root,
            pkg("a", "amd64"),
            pkg("b", "amd64"),
            pkg("c", "amd64"),
            pkg("d", "amd64"),
            pkg("e", "amd64"),
            pkg("f", "amd64"),
        ],
        &[desktop()],
        &[
            (Need::Component, &[]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Unknown, &["desktop"]),
            (Unknown, &["desktop"]),
        ],
    );
}

#[test]
fn versioned_target_accepts_real_package_and_versioned_provides() {
    for (versioned, expected) in [(true, Free), (false, Unknown)] {
        let mut root = pkg("root", "amd64");
        root.depends = vec![Relation {
            alternatives: vec![target("library", None, versioned)],
        }];
        check(
            &[
                root,
                pkg("library", "amd64"),
                offers(pkg("provider", "amd64"), "library", Some("1")),
                offers(pkg("old-provider", "amd64"), "library", None),
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (Unknown, &["desktop"]),
                (Unknown, &["desktop"]),
                if expected == Free {
                    (Free, &[])
                } else {
                    (Unknown, &["desktop"])
                },
            ],
        );
    }
}

#[test]
fn filters_version_and_architecture_before_counting_providers() {
    let mut root = pkg("root", "arm64");
    root.depends = vec![Relation {
        alternatives: vec![target("virtual-lib", None, true)],
    }];
    let mut foreign = offers(pkg("foreign", "amd64"), "virtual-lib", Some("1"));
    foreign.multi_arch = MultiArch::Foreign;
    check(
        &[
            root,
            offers(pkg("wrong-arch", "amd64"), "virtual-lib", Some("1")),
            offers(pkg("no-version", "arm64"), "virtual-lib", None),
            foreign,
        ],
        &[desktop()],
        &[
            (Need::Component, &[]),
            (Free, &[]),
            (Free, &[]),
            (Required, &["desktop"]),
        ],
    );
}

#[test]
fn unqualified_architecture_uses_requester_except_for_all() {
    for (source, amd64, arm64) in [("all", Unknown, Free), ("arm64", Free, Unknown)] {
        let mut allowed = pkg("library", "s390x");
        allowed.multi_arch = MultiArch::Allowed;
        let mut same = pkg("library", "ppc64el");
        same.multi_arch = MultiArch::Same;
        let mut foreign = pkg("library", "riscv64");
        foreign.multi_arch = MultiArch::Foreign;
        let why: &[&str] = &["desktop"];
        check(
            &[
                requires(pkg("root", source), &["library"]),
                pkg("library", "amd64"),
                pkg("library", "arm64"),
                pkg("library", "all"),
                allowed,
                same,
                foreign,
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (amd64, if amd64 == Free { &[] } else { why }),
                (arm64, if arm64 == Free { &[] } else { why }),
                (Unknown, why),
                (Free, &[]),
                (Free, &[]),
                (Unknown, why),
            ],
        );
    }
}

#[test]
fn any_architecture_accepts_direct_and_virtual_providers() {
    let mut root = pkg("root", "arm64");
    root.depends = vec![Relation {
        alternatives: vec![target("library", Some("any"), false)],
    }];
    check(
        &[
            root,
            pkg("library", "s390x"),
            offers(pkg("virtual-provider", "riscv64"), "library", None),
            pkg("unrelated", "all"),
        ],
        &[desktop()],
        &[
            (Need::Component, &[]),
            (Unknown, &["desktop"]),
            (Unknown, &["desktop"]),
            (Free, &[]),
        ],
    );
}

#[test]
fn one_name_is_looked_up_separately_for_each_requester() {
    let versioned = Relation {
        alternatives: vec![target("virtual-lib", None, true)],
    };
    let mut beta = pkg("beta", "amd64");
    beta.depends.push(versioned);
    let alpha = requires(pkg("alpha", "amd64"), &["virtual-lib", "lib"]);
    let arm = requires(pkg("alpha", "arm64"), &["lib"]);
    let provider = offers(pkg("provider", "amd64"), "other-lib", None);
    let provider = offers(provider, "virtual-lib", None);
    let libs = [provider, pkg("lib", "amd64"), pkg("lib", "arm64")];
    let mut packages = vec![alpha, arm, beta];
    let components = ["alpha", "beta"].map(|id| component(id, &[id], &[]));
    for _ in 0..2 {
        let rows = [&packages[..], &libs].concat();
        let root: (Need, &[&str]) = (Need::Component, &[]);
        let needed: (Need, &[&str]) = (Required, &["alpha"]);
        check(
            &rows,
            &components,
            &[root, root, root, needed, needed, needed],
        );
        packages.reverse();
    }
}

#[test]
fn native_and_literal_qualifiers_override_requester_and_foreign() {
    for (qualifier, platform) in [("native", "amd64"), ("ppc64el", "ppc64el")] {
        let mut root = pkg("root", "arm64");
        root.pre_depends = vec![Relation {
            alternatives: vec![target("library", Some(qualifier), false)],
        }];
        let mut foreign = pkg("library", "s390x");
        foreign.multi_arch = MultiArch::Foreign;
        check(
            &[
                root,
                pkg("library", platform),
                offers(pkg("provider", "all"), "library", None),
                pkg("library", "arm64"),
                foreign,
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (Unknown, &["desktop"]),
                (Unknown, &["desktop"]),
                (Free, &[]),
                (Free, &[]),
            ],
        );
    }
}

#[test]
fn provider_union_deduplicates_names_and_overlapping_alternatives() {
    for include_other in [false, true] {
        let mut root = pkg("root", "amd64");
        root.depends = vec![Relation {
            alternatives: vec![
                target("unavailable", None, false),
                target("library", None, false),
                target("alias", None, false),
                target("library", Some("any"), false),
            ],
        }];
        let provider = offers(
            offers(pkg("library", "amd64"), "library", None),
            "alias",
            None,
        );
        let mut rows = vec![root, provider];
        let mut expected: Vec<(Need, &[&str])> = vec![(Need::Component, &[])];
        if include_other {
            rows.push(offers(pkg("other", "arm64"), "library", None));
            expected.extend([(Unknown, &["desktop"][..]); 2]);
        } else {
            expected.push((Required, &["desktop"]));
        }
        check(&rows, &[desktop()], &expected);
    }
}

#[test]
fn self_satisfaction_discards_entire_relation_only_when_eligible() {
    for (qualifier, expected) in [(None, Free), (Some("any"), Free), (Some("arm64"), Required)] {
        let mut root = offers(
            requires(pkg("root", "amd64"), &["independent"]),
            "alias",
            None,
        );
        root.depends.extend([
            Relation {
                alternatives: vec![target("first", None, false), target("root", None, false)],
            },
            Relation {
                alternatives: vec![target("alias", qualifier, false)],
            },
        ]);
        check(
            &[
                root,
                pkg("first", "amd64"),
                pkg("alias", "all"),
                pkg("independent", "amd64"),
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (Free, &[]),
                (expected, if expected == Free { &[] } else { &["desktop"] }),
                (Required, &["desktop"]),
            ],
        );
    }
}

#[test]
fn membership_matches_every_present_architecture_but_never_provides() {
    check(
        &[
            requires(pkg("root", "amd64"), &["native-lib"]),
            offers(pkg("impostor", "all"), "root", None),
            requires(pkg("root", "arm64"), &["foreign-lib"]),
            pkg("native-lib", "amd64"),
            pkg("foreign-lib", "arm64"),
            pkg("root-extra", "amd64"),
        ],
        &[component("desktop", &["root", "missing", "root"], &[])],
        &[
            (Need::Component, &[]),
            (Free, &[]),
            (Need::Component, &[]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Free, &[]),
        ],
    );
}

#[test]
fn recorded_names_seed_live_and_missing_components_without_arch_or_version_filter() {
    check(
        &[
            pkg("root", "amd64"),
            pkg("shared-name", "arm64"),
            offers(pkg("alias-provider", "s390x"), "shared-name", None),
            requires(offers(pkg("direct", "riscv64"), "direct", None), &["leaf"]),
            pkg("leaf", "riscv64"),
            offers(pkg("virtual-provider", "ppc64el"), "virtual-only", None),
            pkg("unused", "amd64"),
        ],
        &[
            component("desktop", &["root"], &["shared-name", "direct", "missing"]),
            component(
                "missing",
                &["missing-root"],
                &["shared-name", "virtual-only"],
            ),
        ],
        &[
            (Need::Component, &[]),
            (Unknown, &["desktop", "missing"]),
            (Unknown, &["desktop", "missing"]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Required, &["missing"]),
            (Free, &[]),
        ],
    );
}

#[test]
fn certainty_upgrades_at_a_join_and_propagates_beyond_it() {
    for reverse in [false, true] {
        let mut root = requires(pkg("root", "amd64"), &["certain"]);
        root.depends.push(Relation {
            alternatives: vec![target("maybe", None, false), target("other", None, false)],
        });
        if reverse {
            root.depends.reverse();
        }
        check(
            &[
                root,
                requires(pkg("maybe", "amd64"), &["join", "maybe-leaf"]),
                pkg("other", "amd64"),
                requires(pkg("certain", "amd64"), &["detour"]),
                requires(pkg("detour", "amd64"), &["join"]),
                requires(pkg("join", "amd64"), &["tail"]),
                pkg("tail", "amd64"),
                pkg("maybe-leaf", "amd64"),
            ],
            &[desktop()],
            &[
                (Need::Component, &[]),
                (Unknown, &["desktop"]),
                (Unknown, &["desktop"]),
                (Required, &["desktop"]),
                (Required, &["desktop"]),
                (Required, &["desktop"]),
                (Required, &["desktop"]),
                (Unknown, &["desktop"]),
            ],
        );
    }
}

#[test]
fn component_membership_and_other_components_attribution_coexist() {
    let mut alpha = requires(pkg("alpha-root", "amd64"), &["chain"]);
    alpha.depends.push(Relation {
        alternatives: vec![
            target("zeta-root", None, false),
            target("alternative", None, false),
        ],
    });
    check(
        &[
            alpha,
            requires(pkg("zeta-root", "amd64"), &["alpha-root", "chain"]),
            pkg("alternative", "amd64"),
            requires(pkg("chain", "amd64"), &["leaf"]),
            pkg("leaf", "amd64"),
            requires(pkg("middle-root", "amd64"), &["alternative"]),
        ],
        &[
            component("zeta", &["zeta-root"], &[]),
            component("middle", &["middle-root"], &[]),
            component("alpha", &["alpha-root"], &[]),
        ],
        &[
            (Need::Component, &["zeta"]),
            (Need::Component, &["alpha"]),
            (Required, &["alpha", "middle", "zeta"]),
            (Required, &["alpha", "zeta"]),
            (Required, &["alpha", "zeta"]),
            (Need::Component, &[]),
        ],
    );
}

#[test]
fn duplicate_component_ids_merge_membership_and_recorded_names() {
    let first = component("desktop", &["first"], &["recorded-a"]);
    let second = component("desktop", &["second"], &["recorded-b"]);
    check(
        &[
            requires(pkg("first", "amd64"), &["second", "shared"]),
            requires(pkg("second", "amd64"), &["first", "shared"]),
            pkg("shared", "amd64"),
            pkg("recorded-a", "amd64"),
            pkg("recorded-b", "amd64"),
        ],
        &[first, second],
        &[
            (Need::Component, &[]),
            (Need::Component, &[]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
            (Required, &["desktop"]),
        ],
    );
}

#[test]
fn shared_needs_another_present_source_but_counts_possible_edges() {
    let mut source = requires(pkg("outside", "amd64"), &["certain"]);
    source.pre_depends.push(Relation {
        alternatives: vec![
            target("maybe-a", None, false),
            target("maybe-b", None, false),
        ],
    });
    source.depends.push(Relation {
        alternatives: vec![
            target("outside", None, false),
            target("discarded", None, false),
        ],
    });
    check(
        &[
            source,
            pkg("certain", "amd64"),
            pkg("maybe-a", "amd64"),
            offers(pkg("provider", "amd64"), "maybe-b", None),
            pkg("discarded", "amd64"),
            requires(pkg("self-only", "amd64"), &["self-only"]),
        ],
        &[],
        &[
            (Free, &[]),
            (Shared, &[]),
            (Shared, &[]),
            (Shared, &[]),
            (Free, &[]),
            (Free, &[]),
        ],
    );
}

#[test]
fn long_cycle_terminates_and_preserves_every_verdict() {
    const ROWS: usize = 8192;
    let names: Vec<_> = (0..ROWS).map(|i| format!("node-{i}")).collect();
    let rows: Vec<_> = (0..ROWS)
        .map(|i| requires(pkg(&names[i], "amd64"), &[&names[(i + 1) % ROWS]]))
        .collect();
    let mut expected: Vec<(Need, &[&str])> = vec![(Required, &["desktop"]); ROWS];
    expected[0] = (Need::Component, &[]);
    // Keep the traversal to a finite stack budget across test runners.
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            check(&rows, &[component("desktop", &[&names[0]], &[])], &expected);
        })
        .expect("start the long-cycle check")
        .join()
        .expect("complete the long-cycle check");
}

#[test]
fn many_consumers_share_one_virtual_provider_set() {
    const COUNT: usize = 4000;
    let rows: Vec<_> = std::iter::once(requires(pkg("root", "amd64"), &["consumer-0"]))
        .chain(
            (0..COUNT).map(|i| offers(pkg(&format!("provider-{i}"), "amd64"), "virtual-lib", None)),
        )
        .chain(
            (0..COUNT).map(|i| requires(pkg(&format!("consumer-{i}"), "amd64"), &["virtual-lib"])),
        )
        .collect();
    let mut expected: Vec<(Need, &[&str])> = vec![(Free, &[]); rows.len()];
    expected[0] = (Need::Component, &[]);
    expected[1..=COUNT].fill((Unknown, &["desktop"]));
    expected[COUNT + 1] = (Required, &["desktop"]);
    check(&rows, &[desktop()], &expected);
}

#[test]
fn pre_depends_dependent_multi_arch_and_equal_architectures_change_nothing() {
    // A `Pre-Depends` on oneself is dropped too, and that the dependent is
    // `foreign` does not admit another architecture.
    let mut root = offers(pkg("root", "amd64"), "library", None);
    root.multi_arch = MultiArch::Foreign;
    root.pre_depends = requires(pkg("root", "amd64"), &["library"]).depends;
    root = requires(root, &["tool"]);
    let rows = [root, pkg("library", "amd64"), pkg("tool", "arm64")];
    let free = (Free, &[][..]);
    check(&rows, &[desktop()], &[(Need::Component, &[]), free, free]);
    // Two rows of one architecture are still two rows.
    let provider = offers(pkg("provider", "amd64"), "library", None);
    check(
        &[pkg("library", "amd64"), provider],
        &[component("desktop", &[], &["library"])],
        &[(Unknown, &["desktop"]), (Unknown, &["desktop"])],
    );
}
