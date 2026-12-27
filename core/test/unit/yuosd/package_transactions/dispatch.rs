use super::{Phase, Record, prepare_dispatch};
use serde_json::json;
use std::cell::Cell;

fn input() -> Record {
    let mut r = super::failure_tests::sample(Phase::Retiring);
    r.cleanup_confirmed = true;
    r.plan=Some(serde_json::from_value(json!({
        "delivery":{"digest":"1".repeat(64),"status_sha256":"2".repeat(64),"packages":[],"reviews":[],"affected_apps":[],"hook_consumed":false},
        "actions":[{"package":"yuos-desktop","old_version":"2","old_architecture":"amd64","version":"2","architecture":"amd64","query":"yuos-desktop:amd64","purge":false}],
        "removed_apps":[],"baseline":null
    })).unwrap());
    r
}
#[tokio::test]
async fn dispatch_records_before_publishing() {
    for marked in [true, false] {
        let mut r = input();
        let state = Cell::new(0);
        let id = r.request_id.clone();
        let result = prepare_dispatch(
            &mut r,
            async |tx, plan| {
                assert_eq!(tx, id);
                assert_eq!(plan.actions.len(), 1);
                assert_eq!(plan.actions[0].package, "yuos-desktop");
                assert_eq!(state.replace(1), 0);
                tokio::task::yield_now().await;
                assert_eq!(state.replace(2), 1);
                Ok(marked)
            },
            |published| {
                assert_eq!(state.replace(3), 2);
                assert_eq!(published.phase, Phase::Dispatching);
                assert!(published.cleanup_confirmed);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(result, marked);
        assert_eq!(state.get(), 3);
        assert_eq!(r.phase, Phase::Dispatching);
    }
}
#[tokio::test]
async fn dispatch_refuses_unrecorded_install() {
    let mut r = input();
    let before = serde_json::to_value(&r).unwrap();
    let result = prepare_dispatch(
        &mut r,
        async |_, _| Err("no receipt".to_string()),
        |_| panic!("published before receipt"),
    )
    .await;
    assert!(result.is_err());
    assert_eq!(serde_json::to_value(&r).unwrap(), before);
    let mut r = input();
    let calls = Cell::new(0);
    let result = prepare_dispatch(
        &mut r,
        async |_, _| Ok(true),
        |_| {
            calls.set(calls.get() + 1);
            Err("save".to_string())
        },
    )
    .await;
    assert!(result.is_err());
    assert_eq!(calls.get(), 1);
}
#[tokio::test]
async fn dispatch_requires_approved_plan() {
    for missing in [true, false] {
        let mut r = input();
        if missing {
            r.plan = None;
        } else {
            r.cleanup_confirmed = false;
        }
        let result = prepare_dispatch(
            &mut r,
            async |_, _| panic!("unready prewrite"),
            |_| panic!("unready publish"),
        )
        .await;
        assert!(result.is_err());
        assert_eq!(r.phase, Phase::Retiring);
    }
}

async fn check_noncomponent_publish_failure(mut r: Record) {
    // The replacement is visible on disk, but its directory sync failed.
    let mut visible = None;
    let err = prepare_dispatch(
        &mut r,
        async |_, _| Ok(false),
        |published| {
            assert_eq!(published.phase, Phase::Dispatching);
            assert!(visible.replace(published.clone()).is_none());
            Err("sync failed".into())
        },
    )
    .await
    .unwrap_err();
    let mut current = visible.unwrap();
    let saved = Cell::new(0);
    super::record_failure(&mut current, r.phase, err, |record| {
        assert_eq!(record.phase, Phase::Indeterminate);
        saved.set(saved.get() + 1);
        Ok(())
    })
    .unwrap();
    assert_eq!(saved.get(), 1);
    assert_eq!(current.phase, Phase::Indeterminate);
}

#[tokio::test]
async fn dispatch_preserves_empty_restore_uncertainty() {
    let mut r = input();
    r.phase = Phase::Planning;
    r.plan.as_mut().unwrap().actions.clear();
    r.operation = super::Operation::Restore {
        package: "editor".into(),
        previous_version: Some("2".into()),
        was_held: true,
        mutation_session: "session".into(),
        mutation_seq: 42,
    };
    check_noncomponent_publish_failure(r).await;
}

#[tokio::test]
async fn dispatch_preserves_ordinary_upgrade_uncertainty() {
    let mut r = input();
    let mut plan = serde_json::to_value(r.plan.as_ref().unwrap()).unwrap();
    plan["actions"][0]["package"] = json!("editor");
    plan["actions"][0]["query"] = json!("editor:amd64");
    plan["baseline"] = json!({"verified": {}, "quarantined": []});
    r.plan = Some(serde_json::from_value(plan).unwrap());
    check_noncomponent_publish_failure(r).await;
}
