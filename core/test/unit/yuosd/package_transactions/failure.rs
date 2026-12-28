use super::{Operation, Phase, Record, SCHEMA, record_failure};
use serde_json::json;
use std::cell::Cell;

#[test]
fn protected_snapshot_refuses_the_whole_batch_before_changes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("launcher");
    std::fs::write(&file, "original").unwrap();
    let packages = vec!["yuos-app-demo".into(), "yuos-app-browser".into()];
    for operation in [
        Operation::RemovePackages { packages: packages.clone() },
        Operation::PurgePackages { packages },
        Operation::Remove { package: "yuos-app-browser:amd64".into() },
        Operation::Purge { package: "yuos-app-browser".into() },
    ] {
        let mut record = sample(Phase::Accepted);
        record.request_id.clear(); // Never write system state if the guard regresses.
        record.operation = operation;
        let result = super::begin_planning(&mut record)
            .and_then(|()| std::fs::remove_file(&file).map_err(|error| error.to_string()));
        assert_eq!(record.phase, Phase::Accepted);
        assert_eq!(result.unwrap_err(),
            "PROTECTED_DIRECT: yuos-app-browser is part of Yu OS and cannot be removed");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
    }
}

#[test]
fn snapshot_interruption_depends_on_saved_dispatch_only() {
    for operation in [
        Operation::InstallRelease { package: "yuos-app-demo".into(), version: "1".into() },
        Operation::Remove { package: "yuos-app-demo".into() },
        Operation::RemovePackages { packages: vec!["hello".into(), "yuos-app-demo".into()] },
    ] {
        for (phase, expected) in [
            (Phase::Planning, Phase::NotApplied),
            (Phase::Dispatching, Phase::Indeterminate),
            (Phase::Indeterminate, Phase::Indeterminate),
        ] {
            let mut r = sample(phase);
            r.operation = operation.clone();
            assert!(super::recover_snapshot(&mut r));
            assert_eq!(r.phase, expected);
            assert!(r.completion.is_none());
            assert!(r.error.is_some());
            r.phase = phase;
            r.error = Some("receipt removal failed".into());
            assert!(super::recover_snapshot(&mut r));
            assert_eq!(r.error.as_deref(), Some("receipt removal failed"));
        }
    }
}

#[test]
fn one_app_in_a_batch_is_enough_to_look_for_its_snapshot() {
    let batch = |names: &[&str]| Operation::RemovePackages {
        packages: names.iter().map(|name| name.to_string()).collect(),
    };
    assert!(batch(&["hello", "yuos-app-demo"]).removes_any_app());
    assert!(!batch(&["hello", "yuos-app-demo"]).removes_apps());
    assert!(batch(&["yuos-app-demo:amd64"]).removes_any_app());
    assert!(!batch(&["hello"]).removes_any_app());
    let mut r = sample(Phase::Planning);
    r.operation = batch(&["hello"]);
    assert!(!super::recover_snapshot(&mut r));
}

#[test]
fn failed_snapshot_save_prevents_mutation_even_if_record_became_visible() {
    let mut r = sample(Phase::Planning);
    r.operation = Operation::Remove { package: "yuos-app-demo".into() };
    let mut visible = None;
    let result = super::dispatch_snapshot(&mut r, |saved| {
        visible = Some(serde_json::to_vec(saved).unwrap());
        Err("sync failed".into())
    });
    assert_eq!(result.unwrap_err(), "sync failed");
    assert_eq!(r.phase, Phase::Planning);
    let mut current: Record = serde_json::from_slice(&visible.unwrap()).unwrap();
    assert_eq!(current.phase, Phase::Dispatching);
    record_failure(&mut current, r.phase, "sync failed".into(), |_| Ok(())).unwrap();
    assert_eq!(current.phase, Phase::NotApplied);
}

#[test]
fn second_snapshot_failure_keeps_first_change_and_marks_batch_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first");
    let second = dir.path().join("second");
    std::fs::write(&first, "launcher").unwrap();
    std::fs::create_dir(&second).unwrap();
    let mut r = sample(Phase::Planning);
    r.operation = Operation::RemovePackages {
        packages: vec!["yuos-app-first".into(), "yuos-app-second".into()],
    };
    let mut writes = 0;
    let result = [&first, &second].into_iter().try_for_each(|file| {
        super::dispatch_snapshot(&mut r, |saved| {
            assert_eq!(saved.phase, Phase::Dispatching);
            writes += 1;
            Ok(())
        })?;
        std::fs::remove_file(file).map_err(|error| error.to_string())
    });
    assert_eq!(writes, 1);
    assert!(!first.exists() && second.exists());
    let attempted = r.phase;
    record_failure(&mut r, attempted, result.unwrap_err(), |_| Ok(())).unwrap();
    assert_eq!(r.phase, Phase::Indeterminate);
    assert!(r.completion.is_none());
}

pub(super) fn sample(phase: Phase) -> Record {
    Record {
        schema_version: SCHEMA,
        request_id: "a".repeat(32),
        invocation_id: "fixture".into(),
        invocation_binding: "binding".into(),
        owner_uid: 1000,
        session_id: "one".into(),
        app_id: None,
        grant_ref: "fixture".into(),
        operation: Operation::UpgradeAll,
        phase,
        accepted_at: "2026-01-01T00:00:00Z".into(),
        affected_apps: vec![],
        impact: None,
        cleanup_started: false,
        cleanup_confirmed: false,
        cleanup_inflight: None,
        retired_apps: vec![],
        children: vec![],
        plan: None,
        flatpak_plan: None,
        rollback: None,
        completion: None,
        error: None,
    }
}
#[test]
fn failure_preserves_terminal_evidence() {
    for phase in [Phase::Applied, Phase::NotApplied] {
        let mut r = sample(phase);
        r.completion = Some(json!({"proof":"original"}));
        r.error = Some("previous".into());
        let before = serde_json::to_value(&r).unwrap();
        record_failure(&mut r, Phase::Applied, "late".into(), |_| {
            panic!("terminal write")
        })
        .unwrap();
        assert_eq!(serde_json::to_value(&r).unwrap(), before);
    }
}
#[test]
fn failure_before_publish_is_unconfirmed() {
    for phase in [
        Phase::Accepted,
        Phase::Planning,
        Phase::Dispatching,
        Phase::Indeterminate,
    ] {
        let mut r = sample(phase);
        let calls = Cell::new(0);
        record_failure(&mut r, Phase::Applied, "failed".into(), |saved| {
            calls.set(calls.get() + 1);
            assert_eq!(saved.phase, Phase::Indeterminate);
            assert!(saved.completion.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
    }
}
#[test]
fn failure_preserves_pre_dispatch_and_cleanup() {
    for (phase, cleanup, expected) in [
        (Phase::Planning, false, Phase::NotApplied),
        (Phase::Retiring, true, Phase::CleanupPending),
        (Phase::Dispatching, false, Phase::Indeterminate),
    ] {
        let mut r = sample(phase);
        if cleanup {
            r.cleanup_inflight = Some("fixture".into());
        }
        let err = record_failure(&mut r, phase, "initial".into(), |saved| {
            assert_eq!(saved.phase, expected);
            assert_eq!(saved.error.as_deref(), Some("initial"));
            Err("save".into())
        })
        .unwrap_err();
        assert_eq!(err, "save");
    }
}

#[test]
fn failure_requires_exact_child_evidence() {
    use super::{Child, completed_children};

    let child = Child {
        pid: 42,
        start: 9,
        ended: true,
        exit_code: Some(0),
    };
    let same_version = json!({"package":"yuos-desktop","old_version":"2","old_architecture":"amd64","version":"2","architecture":"amd64","query":"yuos-desktop:amd64","purge":false});
    for (restore, payload, expected) in [
        (false, false, 0),
        (false, true, 1),
        (true, false, 1),
        (true, true, 2),
    ] {
        let mut r = sample(Phase::Indeterminate);
        if restore {
            r.operation = Operation::Restore {
                package: "yuos-desktop".into(),
                previous_version: Some("2".into()),
                was_held: false,
                mutation_session: "fixture".into(),
                mutation_seq: 1,
            };
        }
        let actions = if payload {
            vec![same_version.clone()]
        } else {
            vec![]
        };
        r.plan=Some(serde_json::from_value(json!({
            "delivery":{"digest":"1".repeat(64),"status_sha256":"2".repeat(64),"packages":[],"reviews":[],"affected_apps":[],"hook_consumed":payload},
            "actions":actions,"removed_apps":[],"baseline":null
        })).unwrap());
        for count in 0..=3 {
            r.children = (0..count)
                .map(|i| Child {
                    pid: child.pid + i,
                    ..child.clone()
                })
                .collect();
            assert_eq!(completed_children(&r).is_ok(), count == expected);
        }
        r.children.truncate(expected as usize);
        for i in 0..r.children.len() {
            for (ended, code) in [(false, Some(0)), (true, None), (true, Some(1))] {
                r.children[i].ended = ended;
                r.children[i].exit_code = code;
                assert!(completed_children(&r).is_err());
            }
            r.children[i].exit_code = Some(0);
        }
        completed_children(&r).unwrap();
    }
}
