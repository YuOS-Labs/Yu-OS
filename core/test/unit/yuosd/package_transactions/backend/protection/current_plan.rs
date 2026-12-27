#[tokio::test]
async fn current_plan_observes_only_removals_and_fails_closed() {
    use super::check_with;
    let upgrade = Action {
        version: Some("2".into()),
        architecture: Some("amd64".into()),
        purge: false,
        ..remove("yuos-core")
    };
    for actions in [vec![], vec![upgrade]] {
        check_with(&actions, &[], || async { panic!("unexpected read") })
            .await
            .unwrap();
    }
    let actions = [remove("editor")];
    for failure in [Err("/private/test".into()), Ok(snapshot("unknown"))] {
        let msg = check_with(&actions, &["editor"], || async { failure })
            .await
            .unwrap_err();
        assert!(msg.starts_with("PROTECTION_UNKNOWN:"));
        assert!(!msg.contains("/private") && !msg.contains("editor"));
    }
}

#[tokio::test]
async fn current_plan_uses_live_evidence_and_all_targets() {
    use super::check_with;
    let reads = std::cell::Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        async { Ok(snapshot("missing")) }
    };
    for package in ["yuos-desktop", "yuos-desktop-ubuntu", "yuos-core"] {
        for (targets, code) in [
            (vec![package], "PROTECTED_DIRECT:"),
            (vec!["editor"], "PROTECTED_DEPENDENCY:"),
            (vec![], "PROTECTED_DEPENDENCY:"),
        ] {
            let mut actions = [remove("editor"), remove(package)];
            for _ in 0..2 {
                let error = check_with(&actions, &targets, read).await.unwrap_err();
                assert!(error.starts_with(code) && error.contains(package));
                actions.reverse();
            }
        }
    }
    assert_eq!(reads.get(), 18);
    let actions = [remove("editor"), remove("helium-bin")];
    check_with(&actions, &[], || async { Ok(snapshot("retired")) })
        .await
        .unwrap();
    let err = check_with(&actions, &[], read).await.unwrap_err();
    assert!(err.starts_with("PROTECTED_DEPENDENCY:"));
    assert_eq!(reads.get(), 19);
    check_with(&[remove("yuos-desktop")], &["yuos-desktop"], || async {
        Ok(snapshot("retired"))
    })
    .await
    .unwrap();
}
