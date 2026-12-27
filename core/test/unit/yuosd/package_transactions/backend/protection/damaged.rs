// A damaged provider may report a different or incomplete dependency list. Preserve
// the last verified dependencies until a healthy observation replaces them.
#[tokio::test]
async fn integrated_desktop_partial_dependencies() {
    for provider in ["yuos-desktop", "yuos-desktop-ubuntu"] {
        for status in [
            "half-installed",
            "unpacked",
            "half-configured",
            "triggers-awaited",
            "triggers-pending",
        ] {
            let mut profile = Profile::default();
            profile
                .observe(
                    Component::Desktop,
                    &[(provider, "installed", &["helium-bin"])],
                    false,
                )
                .unwrap();
            for reported in ["", "new-runtime", ""] {
                let rows = format!(
                    "helium-bin\t2\tamd64\tinstalled\t\t\t\t\n{provider}\t1\tamd64\t{status}\t{reported}\t\t\t\n"
                );
                let observed = collect(
                    || Ok((profile, Origin::Ready)),
                    || async { Ok(rows.into_bytes()) },
                    |_| async { Ok(vec![format!("{provider}:amd64")]) },
                    || panic!("history is not read for a ready record"),
                    |package, owners| {
                        assert_eq!(package, provider);
                        assert_eq!(owners, [format!("{provider}:amd64")]);
                        Ok(Some(Component::Desktop))
                    },
                )
                .await
                .unwrap();
                assert_eq!(observed.health(Component::Desktop), Health::Damaged);
                let error = check_plan(Some(&observed), &[remove("helium-bin")], &["helium-bin"])
                    .err()
                    .unwrap_or_else(|| {
                        panic!("{provider} {status} {reported:?} lost its saved dependency")
                    });
                assert!(error.starts_with("PROTECTED_DEPENDENCY:"));
                if !reported.is_empty() {
                    assert!(observed.profile.requires(Component::Desktop, reported));
                }
                check_plan(Some(&observed), &[upgrade(provider)], &[]).unwrap();
                profile = Profile::decode(&observed.profile.encode().unwrap()).unwrap();
            }
            assert!(profile.requires(Component::Desktop, "new-runtime"));
            profile
                .observe(
                    Component::Desktop,
                    &[(provider, "installed", &["resolved-runtime"])],
                    false,
                )
                .unwrap();
            assert!(profile.requires(Component::Desktop, "resolved-runtime"));
            assert!(!profile.requires(Component::Desktop, "helium-bin"));
            assert!(!profile.requires(Component::Desktop, "new-runtime"));
        }
    }
}

#[test]
fn damaged_reinstall_discards_unconfirmed_dependencies() {
    for provider in ["yuos-desktop", "yuos-desktop-ubuntu"] {
        let mut profile = Profile::default();
        profile
            .observe(
                Component::Desktop,
                &[(provider, "config-files", &["stale-only"])],
                false,
            )
            .unwrap();
        let mut profile = Profile::decode(&profile.encode().unwrap()).unwrap();
        assert_eq!(profile.mark(Component::Desktop), Mark::Unconfirmed);
        profile
            .observe(
                Component::Desktop,
                &[(provider, "unpacked", &["new-direct"])],
                false,
            )
            .unwrap();
        let restored = Profile::decode(&profile.encode().unwrap()).unwrap();
        assert_eq!(restored.mark(Component::Desktop), Mark::Expected);
        assert!(restored.requires(Component::Desktop, "new-direct"));
        assert!(!restored.requires(Component::Desktop, "stale-only"));
    }
}

#[test]
fn damaged_dependency_limit_only_counts_verified_history() {
    let names: Vec<_> = (0..512).map(|i| format!("old-{i}")).collect();
    let deps: Vec<_> = names.iter().map(String::as_str).collect();
    for state in ["installed", "config-files"] {
        let mut profile = Profile::default();
        profile
            .observe(Component::Desktop, &[("yuos-desktop", state, &deps)], false)
            .unwrap();
        let before = profile.encode().unwrap();
        let mut profile = Profile::decode(&before).unwrap();
        let result = profile.observe(
            Component::Desktop,
            &[("yuos-desktop", "half-configured", &["new-direct"])],
            false,
        );
        if state == "installed" {
            assert!(result.unwrap_err().contains("too many dependencies"));
            assert_eq!(profile.encode().unwrap(), before);
        } else {
            result.unwrap();
            assert!(profile.requires(Component::Desktop, "new-direct"));
            assert!(
                deps.iter()
                    .all(|dep| !profile.requires(Component::Desktop, dep))
            );
        }
    }
}

#[test]
fn damaged_reinstall_after_transaction_keeps_only_verified_dependencies() {
    let tx = "0123456789abcdef0123456789abcdef";
    let provider = "yuos-desktop";
    for batch in [false, true] {
        for original in ["config-files", "installed"] {
            let mut profile = Profile::default();
            let old = &["old-only", "shared"];
            profile
                .observe(Component::Desktop, &[(provider, original, old)], false)
                .unwrap();
            let mut profile = Profile::decode(&profile.encode().unwrap()).unwrap();
            let new = &["new-direct", "shared"];
            if batch {
                profile.begin_batch(tx, &[(provider, new)]).unwrap();
            } else {
                profile.begin(tx, provider, new).unwrap();
            }
            let mut profile = Profile::decode(&profile.encode().unwrap()).unwrap();
            if batch {
                profile.finish_batch(tx, false).unwrap();
            } else {
                profile.finish(tx, Component::Desktop, false).unwrap();
            }
            let mut profile = Profile::decode(&profile.encode().unwrap()).unwrap();
            profile
                .observe(
                    Component::Desktop,
                    &[(provider, "unpacked", &["new-direct"])],
                    false,
                )
                .unwrap();
            let restored = Profile::decode(&profile.encode().unwrap()).unwrap();
            assert!(restored.requires(Component::Desktop, "new-direct"));
            assert!(restored.requires(Component::Desktop, "shared"));
            assert_eq!(
                restored.requires(Component::Desktop, "old-only"),
                original == "installed",
                "batch={batch}, original={original}"
            );
        }
    }
}

#[test]
fn damaged_transaction_undo_restores_unconfirmed() {
    let tx = "0123456789abcdef0123456789abcdef";
    let provider = "yuos-desktop";
    let mut profile = Profile::default();
    profile
        .observe(
            Component::Desktop,
            &[(provider, "config-files", &["stale-only"])],
            false,
        )
        .unwrap();
    assert_eq!(profile.mark(Component::Desktop), Mark::Unconfirmed);
    let prior = profile.encode().unwrap();
    for batch in [false, true] {
        let mut profile = Profile::decode(&prior).unwrap();
        if batch {
            profile
                .begin_batch(tx, &[(provider, &["new-direct"])])
                .unwrap();
        } else {
            profile.begin(tx, provider, &["new-direct"]).unwrap();
        }
        let mut profile = Profile::decode(&profile.encode().unwrap()).unwrap();
        assert!(profile.requires(Component::Desktop, "new-direct"));
        assert!(profile.requires(Component::Desktop, "stale-only"));
        if batch {
            profile.finish_batch(tx, true).unwrap();
        } else {
            profile.finish(tx, Component::Desktop, true).unwrap();
        }
        assert_eq!(profile.encode().unwrap(), prior);
    }
}
