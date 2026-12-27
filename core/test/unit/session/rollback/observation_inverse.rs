use super::*;
use crate::session::mutation::MutationRecord;

#[tokio::test]
async fn observation_inverse_busy_retry_and_ambiguous_failure() {
    let _lock = crate::test_env::lock_env();
    let directory = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", directory.path());
    let _log = crate::test_env::TestEnvVarGuard::set("YUOS_LOG_DIR", directory.path());
    let _mode = crate::test_env::TestEnvVarGuard::set("YUOS_PERMS_MODE", "strict");
    let session = store::create("isolated busy package inverse").unwrap();
    let mut latest = None;
    for package in ["older-fixture", "newer-fixture"] {
        latest = Some(
            store::record_mutation(
                &session,
                MutationRecord::new(Mutation::SystemPackage {
                    package: package.into(),
                    previous_version: None,
                    was_held: false,
                }),
            )
            .unwrap(),
        );
    }
    let seq = latest.unwrap();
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
        caps: Some(crate::caps::CapSet::from_caps(vec![crate::caps::Cap::new(
            crate::caps::Verb::SYS_PACKAGE,
            crate::caps::Scope::Wild,
        )])),
        transient_caps: None,
        role: None,
        app_id: None,
        pending_bind: false,
        start_time_ticks: crate::proc::read_start_time_ticks_pub(std::process::id()),
        client: crate::session::SessionClient::default(),
    };
    crate::proc::with_trusted_session_override(row, async {
        let calls = std::cell::Cell::new(0);
        let mut completion = |_: &SessionId, _, _: &str, _: Option<&str>, _| Ok(None);
        let mut submit = |_: &SessionId, n, package: &str, _: Option<&str>, _| {
            assert_eq!(n, seq);
            assert_eq!(package, "newer-fixture");
            calls.set(calls.get() + 1);
            match calls.get() {
                1 => Err(PackageRestoreError::ComponentCheckBusy),
                // Identical text on an ordinary transport failure is NOT proof
                // that the inverse never reached the broker.
                2 => Err(String::from(
                    "The system components are being checked; nothing was started. Try again shortly",
                )
                .into()),
                _ => panic!("an uncertain operation cannot be replayed"),
            }
        };
        let first = rollback_with_package_restore(&session, &mut submit, &mut completion);
        let outcomes = first.unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].seq, seq);
        assert_eq!(outcomes[0].verb, "sys.package");
        assert_eq!(outcomes[0].status, Status::Failed);
        // Direct session undo forwards this field to the caller verbatim.
        assert_eq!(
            outcomes[0].detail,
            "the system components are being checked; this inverse was not dispatched. \
             Request the rollback again shortly"
        );
        assert_eq!(calls.get(), 1);
        assert!(load_rolled_back(&session).unwrap().is_empty());
        assert_eq!(load_uncertain(&session).unwrap(), None);

        // Only a new explicit request may retry. A lost response must
        // retain evidence and stop ordered replay, including older entries.
        let _second = rollback_with_package_restore(&session, &mut submit, &mut completion);
        assert_eq!(calls.get(), 2);
        assert_eq!(load_uncertain(&session).unwrap(), Some(seq));
        assert!(load_rolled_back(&session).unwrap().is_empty());
        assert!(rollback_with_package_restore(&session, &mut submit, &mut completion).is_err());
        assert_eq!(calls.get(), 2);
        assert_eq!(load_uncertain(&session).unwrap(), Some(seq));
    })
    .await;
}
