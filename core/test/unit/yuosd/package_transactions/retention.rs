use super::super::{Child, Phase, Record, failure_tests::sample, reached_components};
use super::{exclusively, expired, sweep};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

/// `rank` is the acceptance order: a larger one was accepted later.
fn record(rank: usize, phase: Phase) -> Record {
    let mut record = sample(phase);
    record.request_id = format!("{rank:032x}");
    record.accepted_at = format!(
        "2026-01-01T{:02}:{:02}:{:02}+00:00",
        rank / 3600,
        rank / 60 % 60,
        rank % 60
    );
    record
}

fn settled(from: usize, count: usize) -> Vec<Record> {
    (from..from + count)
        .map(|rank| {
            let phase = [Phase::Applied, Phase::NotApplied][rank % 2];
            record(rank, phase)
        })
        .collect()
}

fn id(rank: usize) -> String {
    format!("{rank:032x}")
}

/// A request stopped before dispatch that may still own a component entry.
fn component(rank: usize) -> Record {
    let mut record = record(rank, Phase::NotApplied);
    record.cleanup_confirmed = true;
    record.plan = Some(
        serde_json::from_value(json!({
            "delivery":{"digest":"1".repeat(64),"status_sha256":"2".repeat(64),"packages":[],
                "reviews":[],"affected_apps":[],"hook_consumed":false},
            "actions":[{"package":"yuos-desktop","old_version":"2","old_architecture":"amd64",
                "version":"2","architecture":"amd64","query":"yuos-desktop:amd64","purge":false}],
            "removed_apps":[],"baseline":{"verified":{},"quarantined":[]}
        }))
        .unwrap(),
    );
    assert!(reached_components(&record));
    record
}

#[test]
fn retention_keeps_the_newest_settled_requests() {
    let none = HashSet::new();
    assert!(expired(&settled(0, 200), &none).is_empty());
    let mut list = settled(0, 203);
    assert_eq!(expired(&list, &none), [id(0), id(1), id(2)]);
    list.reverse();
    assert_eq!(expired(&list, &none), [id(0), id(1), id(2)]);
    // A running request is neither removed nor counted.
    let running = HashSet::from([id(0), id(202)]);
    assert_eq!(expired(&list, &running), [id(1)]);
    // Equal times still give one repeatable answer.
    for record in &mut list {
        record.accepted_at = "2026-01-01T00:00:00+00:00".into();
    }
    let first = expired(&list, &none);
    assert_eq!(first.len(), 3);
    list.reverse();
    assert_eq!(expired(&list, &none), first);
}

#[test]
fn retention_never_selects_or_counts_unsettled_requests() {
    let mut unsettled: Vec<Record> = [
        Phase::Accepted,
        Phase::Planning,
        Phase::AwaitingAppConfirmation,
        Phase::Retiring,
        Phase::CleanupPending,
        Phase::Dispatching,
        Phase::Indeterminate,
    ]
    .into_iter()
    .enumerate()
    .map(|(rank, phase)| record(rank, phase))
    .collect();
    unsettled.push(component(7));
    // Whatever the phase says, an unconfirmed stop is the only evidence of it.
    for (rank, phase) in [(8, Phase::Applied), (9, Phase::NotApplied)] {
        let mut record = record(rank, phase);
        record.cleanup_started = true;
        record.cleanup_inflight = Some("fixture".into());
        unsettled.push(record);
    }
    let none = HashSet::new();
    let mut list = unsettled.clone();
    list.extend(settled(10, 200));
    assert!(expired(&list, &none).is_empty());
    list.push(record(210, Phase::Applied));
    assert_eq!(expired(&list, &none), [id(10)]);
    // Newer unsettled requests do not push settled ones out either.
    let mut list = settled(0, 200);
    list.extend((200..260).map(|rank| record(rank, Phase::Indeterminate)));
    assert!(expired(&list, &none).is_empty());
}

#[test]
fn retention_settles_ordinary_outcomes() {
    let mut dispatched = component(0);
    dispatched.children.push(Child {
        pid: 2,
        start: 3,
        ended: true,
        exit_code: Some(1),
    });
    let mut stopped = record(1, Phase::NotApplied);
    stopped.cleanup_started = true;
    stopped.retired_apps = vec!["fixture".into()];
    let mut list = vec![dispatched, stopped];
    list.extend(settled(2, 200));
    assert_eq!(expired(&list, &HashSet::new()), [id(0), id(1)]);
}

#[test]
fn sweep_lists_before_it_reads_the_registry() {
    let step = Cell::new(0);
    let removed = RefCell::new(Vec::new());
    sweep(
        || {
            assert_eq!(step.replace(1), 0);
            Ok(settled(0, 201))
        },
        || {
            assert_eq!(step.replace(2), 1);
            Ok(HashSet::new())
        },
        |wanted| {
            assert_eq!((step.replace(3), wanted), (2, id(0).as_str()));
            Ok(record(0, Phase::Applied))
        },
        |gone| {
            assert_eq!(step.replace(4), 3);
            removed.borrow_mut().push(gone.to_string());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(removed.take(), [id(0)]);
}

#[test]
fn sweep_trusts_only_the_second_reading() {
    // The controller saved an unknown outcome after the list was read.
    for phase in [Phase::Indeterminate, Phase::CleanupPending] {
        sweep(
            || Ok(settled(0, 201)),
            || Ok(HashSet::new()),
            |_| Ok(record(0, phase)),
            |_| panic!("removed an unsettled request"),
        )
        .unwrap();
    }
    sweep(
        || Ok(settled(0, 201)),
        || Ok(HashSet::new()),
        |_| Ok(component(0)),
        |_| panic!("removed component evidence"),
    )
    .unwrap();
}

#[test]
fn sweep_failures_never_widen_the_selection() {
    let unread = |_: &str| -> Result<Record, String> { panic!("read without a selection") };
    let kept = |_: &str| -> Result<(), String> { panic!("removed without a selection") };
    assert!(sweep(|| Err("list".into()), || Ok(HashSet::new()), unread, kept).is_err());
    assert!(
        sweep(
            || Ok(settled(0, 201)),
            || Err("registry".into()),
            unread,
            kept
        )
        .is_err()
    );

    // One bad record neither hides the failure nor stops the others.
    let removed = RefCell::new(Vec::new());
    let result = sweep(
        || Ok(settled(0, 204)),
        || Ok(HashSet::new()),
        |wanted| match wanted {
            wanted if wanted == id(0) => Err("unreadable".into()),
            wanted => Ok((0..204)
                .map(|rank| record(rank, Phase::Applied))
                .find(|record| record.request_id == wanted)
                .unwrap()),
        },
        |gone| {
            if gone == id(1) {
                return Err("busy".into());
            }
            removed.borrow_mut().push(gone.to_string());
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(removed.take(), [id(2), id(3)]);
}

#[test]
fn maintenance_never_makes_an_undispatched_request_ambiguous() {
    use crate::yuosd::app_store;

    // Package work, or another check, comes first. The round is skipped, not run late.
    let request = app_store::admit_package_request().unwrap();
    assert!(exclusively(|| panic!("ran beside a package request")).is_none());
    drop(request);
    let check = app_store::try_component_check().unwrap();
    assert!(exclusively(|| panic!("ran beside a component check")).is_none());
    drop(check);

    let ran = exclusively(|| {
        // A rollback takes the acceptance lock without waiting. If maintenance held it,
        // the rollback would fail without the proof that nothing was dispatched.
        assert!(super::super::ACCEPT.try_lock().is_ok());
        // This refusal is that proof.
        assert!(app_store::admit_package_request().is_err());
        7
    });
    assert_eq!(ran, Some(7));
    assert!(app_store::admit_package_request().is_ok());
    assert!(app_store::try_component_check().is_ok());
}
