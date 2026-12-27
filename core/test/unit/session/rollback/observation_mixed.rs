use super::*;
use crate::session::mutation::MutationRecord;

#[tokio::test]
async fn observation_mixed_failure_keeps_first_uncertain_entry() {
    let _lock = crate::test_env::lock_env();
    let directory = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", directory.path());
    let _log = crate::test_env::TestEnvVarGuard::set("YUOS_LOG_DIR", directory.path());
    let _mode = crate::test_env::TestEnvVarGuard::set("YUOS_PERMS_MODE", "strict");
    let session = store::create("isolated mixed rollback").unwrap();
    store::record_mutation(
        &session,
        MutationRecord::new(Mutation::SystemPackage {
            package: "older-fixture".into(),
            previous_version: None,
            was_held: false,
        }),
    )
    .unwrap();
    // A missing inverse blob deterministically fails the first undo, before
    // the older package inverse can overwrite its uncertainty marker.
    let path = directory.path().join("unrestored");
    let seq = store::record_mutation(
        &session,
        MutationRecord::new(Mutation::FsWrite {
            path: path.to_str().unwrap().into(),
            prev_blob: Some("a".repeat(64)),
        }),
    )
    .unwrap();
    let row = crate::proc::SessionInfo {
        session_id: session.as_str().into(),
        pid: std::process::id(),
        command: vec!["isolated-rollback-fixture".into()],
        started_at: chrono::Utc::now().to_rfc3339(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: None,
        parent: None,
        workdir: None,
        exit_code: None,
        ended_at: None,
        tier: None,
        scope: None,
        priority: None,
        caps: Some(crate::caps::CapSet::from_caps(vec![
            crate::caps::Cap::new(crate::caps::Verb::FS_WRITE, crate::caps::Scope::Wild),
            crate::caps::Cap::new(crate::caps::Verb::SYS_PACKAGE, crate::caps::Scope::Wild),
        ])),
        transient_caps: None,
        role: None,
        app_id: None,
        pending_bind: false,
        start_time_ticks: crate::proc::read_start_time_ticks_pub(std::process::id()),
        client: crate::session::SessionClient::default(),
    };

    crate::proc::with_trusted_session_override(row, async {
        let calls = std::cell::Cell::new(0);
        let mut submit = |_: &SessionId, _, _: &str, _: Option<&str>, _| {
            calls.set(calls.get() + 1);
            Err(PackageRestoreError::ComponentCheckBusy)
        };
        let mut completion = |_: &SessionId, _, _: &str, _: Option<&str>, _| Ok(None);
        let outcomes =
            rollback_with_package_restore(&session, &mut submit, &mut completion).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].seq, seq);
        assert_eq!(outcomes[0].status, Status::Failed);
        assert_eq!(load_uncertain(&session).unwrap(), Some(seq));
        assert!(load_rolled_back(&session).unwrap().is_empty());
        assert!(rollback_with_package_restore(&session, &mut submit, &mut completion).is_err());
        assert_eq!(calls.get(), 0);
        assert_eq!(load_uncertain(&session).unwrap(), Some(seq));
        assert!(!path.exists());
    })
    .await;
}
