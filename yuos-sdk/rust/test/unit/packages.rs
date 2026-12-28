use super::*;
use serde_json::json;
use std::cell::Cell;

type Reply = Result<Value, String>;

/// Result, modes of the calls in order, and number of pauses.
type Run = (Result<(), String>, Vec<String>, usize);

/// Runs the loop on a scripted `call`. Only the first `allowed` pauses return true. Every
/// pause must follow exactly one call, and the next call must follow that pause.
fn run(script: Vec<Reply>, allowed: usize) -> Run {
    let mut script = script.into_iter();
    let calls = Cell::new(0);
    let pauses = Cell::new(0);
    let mut modes = Vec::new();
    let result = wait_for_removal(
        |mode| {
            assert_eq!(
                calls.get(),
                pauses.get(),
                "a call without a pause before it"
            );
            calls.set(calls.get() + 1);
            modes.push(mode.to_string());
            script.next().expect("the script is used up")
        },
        || {
            pauses.set(pauses.get() + 1);
            assert_eq!(
                pauses.get(),
                calls.get(),
                "a pause without a call before it"
            );
            pauses.get() <= allowed
        },
    );
    (result, modes, pauses.get())
}

/// The run that submits once and queries `queries` times.
fn queried(result: Result<(), String>, queries: usize, pauses: usize) -> Run {
    let mut modes = vec!["submit".to_string()];
    modes.resize(queries + 1, "status".to_string());
    (result, modes, pauses)
}

/// The run that only ever submits.
fn submitted(result: Result<(), String>, calls: usize, pauses: usize) -> Run {
    (result, vec!["submit".to_string(); calls], pauses)
}

fn status(status: &str) -> Reply {
    Ok(json!({ "status": status }))
}

fn accepted() -> Reply {
    status("accepted")
}

fn transaction(record: Value) -> Reply {
    Ok(json!({ "status": "transaction", "transaction": record }))
}

fn applied_record() -> Value {
    json!({ "phase": "applied", "completion": { "status": "applied" } })
}

fn applied() -> Reply {
    transaction(applied_record())
}

fn failed(text: &str) -> Result<(), String> {
    Err(text.to_string())
}

fn unknown(note: &str) -> Result<(), String> {
    Err(format!("{UNKNOWN}: {note}"))
}

/// One query failure of every kind, with the explanation it carries.
fn failures() -> Vec<(Reply, &'static str)> {
    vec![
        (Err("socket closed".into()), "socket closed"),
        (status("permission_ready"), ""),
        (status("permission_required"), ""),
        (
            Ok(json!({ "status": "unconfirmed", "reason": "no record" })),
            "no record",
        ),
        (Ok(json!({ "transaction": applied_record() })), ""),
        (
            Ok(json!({ "status": 7, "reason": "bad status" })),
            "bad status",
        ),
        (status("recovery_requested"), ""),
    ]
}

#[test]
fn applied_reply_to_submit_succeeds_without_waiting() {
    assert_eq!(run(vec![applied()], 9), submitted(Ok(()), 1, 0));
}

#[test]
fn applied_with_error_text_still_succeeds() {
    let mut record = applied_record();
    record["error"] = json!("cleanup was noisy");
    let script = vec![accepted(), transaction(record)];
    assert_eq!(run(script, 9), queried(Ok(()), 1, 1));
}

#[test]
fn permission_replies_repeat_submit_until_accepted() {
    let script = vec![
        status("permission_required"),
        status("permission_ready"),
        status("permission_required"),
        accepted(),
        applied(),
    ];
    let modes = ["submit", "submit", "submit", "submit", "status"];
    let expected = (Ok(()), modes.map(String::from).to_vec(), 4);
    assert_eq!(run(script, 9), expected);
}

#[test]
fn transaction_reply_never_returns_to_submit() {
    let script = vec![
        transaction(json!({ "phase": "dispatching" })),
        status("permission_required"),
        status("permission_ready"),
        applied(),
    ];
    assert_eq!(run(script, 9), queried(Ok(()), 3, 3));
}

#[test]
fn call_error_before_acceptance_is_returned_unchanged() {
    let script = vec![Err("broker is down".to_string())];
    let expected = submitted(failed("broker is down"), 1, 0);
    assert_eq!(run(script, 9), expected);

    let script = vec![status("permission_required"), Err(String::new())];
    assert_eq!(run(script, 9), submitted(failed(""), 2, 1));
}

#[test]
fn other_status_before_acceptance_ends_with_its_reason() {
    for reply in [
        json!({ "status": "unconfirmed" }),
        json!({ "status": "recovery_requested" }),
        json!({ "status": 7 }),
        json!({ "status": null }),
        json!({ "transaction": applied_record() }),
    ] {
        let expected = submitted(failed(NOT_REMOVED), 1, 0);
        assert_eq!(run(vec![Ok(reply.clone())], 9), expected, "{reply}");

        let mut explained = reply;
        explained["reason"] = json!("Root said no");
        let script = vec![status("permission_required"), Ok(explained.clone())];
        let expected = submitted(failed("Root said no"), 2, 1);
        assert_eq!(run(script, 9), expected, "{explained}");
    }
}

#[test]
fn time_up_before_acceptance_is_not_accepted() {
    let script = vec![status("permission_required")];
    let expected = submitted(failed(NOT_ACCEPTED), 1, 1);
    assert_eq!(run(script, 0), expected);

    let script = vec![status("permission_required"), status("permission_ready")];
    let expected = submitted(failed(NOT_ACCEPTED), 2, 2);
    assert_eq!(run(script, 1), expected);
}

#[test]
fn applied_phase_waits_for_applied_completion() {
    let script = vec![
        transaction(json!({ "phase": "applied" })),
        transaction(json!({ "phase": "applied", "completion": {} })),
        transaction(json!({ "phase": "applied", "completion": { "status": "failed" } })),
        transaction(json!({ "phase": "applied", "completion": null, "error": "x" })),
        applied(),
    ];
    assert_eq!(run(script, 9), queried(Ok(()), 4, 4));
}

#[test]
fn other_phases_keep_waiting() {
    let completed = json!({ "status": "applied" });
    let script = vec![
        transaction(json!({ "phase": "cleanup_pending", "error": "reboot" })),
        transaction(json!({ "phase": "brand_new", "completion": completed })),
        transaction(json!({ "completion": completed })),
        transaction(json!({ "phase": 3 })),
        Ok(json!({ "status": "transaction" })),
        accepted(),
        applied(),
    ];
    assert_eq!(run(script, 9), queried(Ok(()), 6, 6));
}

#[test]
fn not_applied_returns_its_error() {
    for (record, text) in [
        (json!({ "phase": "not_applied", "error": "held" }), "held"),
        (json!({ "phase": "not_applied", "error": "" }), NOT_REMOVED),
        (json!({ "phase": "not_applied" }), NOT_REMOVED),
    ] {
        let first = vec![transaction(record.clone())];
        assert_eq!(run(first, 9), submitted(failed(text), 1, 0), "{record}");

        let later = vec![accepted(), transaction(record.clone())];
        assert_eq!(run(later, 9), queried(failed(text), 1, 1), "{record}");
    }
}

#[test]
fn indeterminate_is_reported_as_unknown() {
    let phase = "indeterminate";
    for (record, result) in [
        (
            json!({ "phase": phase, "error": "power lost" }),
            unknown("power lost"),
        ),
        (json!({ "phase": phase, "error": "" }), failed(UNKNOWN)),
        (json!({ "phase": phase }), failed(UNKNOWN)),
    ] {
        let first = vec![transaction(record.clone())];
        assert_eq!(run(first, 9), submitted(result.clone(), 1, 0), "{record}");

        let later = vec![accepted(), transaction(record.clone())];
        assert_eq!(run(later, 9), queried(result, 1, 1), "{record}");
    }
}

#[test]
fn every_kind_of_query_failure_is_retried_up_to_the_limit() {
    let limit = MAX_FAILED_QUERIES as usize;
    for (reply, note) in failures() {
        let mut script = vec![accepted()];
        script.resize(limit + 1, reply.clone());
        let result = if note.is_empty() {
            failed(UNKNOWN)
        } else {
            unknown(note)
        };
        let expected = queried(result, limit, limit);
        assert_eq!(run(script, 99), expected, "{reply:?}");
    }
}

#[test]
fn the_last_failure_supplies_the_explanation() {
    let limit = MAX_FAILED_QUERIES as usize;
    let explained = |reason: &str| Ok(json!({ "status": "unconfirmed", "reason": reason }));
    for (last, result) in [
        (Err("last error".to_string()), unknown("last error")),
        (explained("last reason"), unknown("last reason")),
        (Err(String::new()), failed(UNKNOWN)),
        (explained(""), failed(UNKNOWN)),
        (status("unconfirmed"), failed(UNKNOWN)),
    ] {
        let mut script = vec![accepted()];
        script.resize(limit, Err("earlier".to_string()));
        script.push(last.clone());
        let expected = queried(result, limit, limit);
        assert_eq!(run(script, 99), expected, "{last:?}");
    }
}

#[test]
fn one_failure_fewer_than_the_limit_can_still_succeed() {
    let limit = MAX_FAILED_QUERIES as usize;
    for (reply, _) in failures() {
        let mut script = vec![accepted()];
        script.resize(limit, reply.clone());
        script.push(applied());
        let expected = queried(Ok(()), limit, limit);
        assert_eq!(run(script, 99), expected, "{reply:?}");
    }
}

#[test]
fn a_valid_reply_clears_the_failure_count() {
    let failures = MAX_FAILED_QUERIES as usize - 1;
    let valid = [
        accepted(),
        transaction(json!({ "phase": "dispatching" })),
        transaction(json!({ "phase": "applied" })),
        Ok(json!({ "status": "transaction" })),
    ];
    let mut script = vec![accepted()];
    for reply in valid {
        script.extend(vec![Err("busy".to_string()); failures]);
        script.push(reply);
    }
    script.extend(vec![status("permission_ready"); failures]);
    script.push(applied());
    let queries = script.len() - 1;
    let expected = queried(Ok(()), queries, queries);
    assert_eq!(run(script, 99), expected);
}

#[test]
fn time_up_after_acceptance_is_unknown() {
    for (script, queries) in [
        (vec![accepted()], 0),
        (vec![transaction(json!({ "phase": "cleanup_pending" }))], 0),
        (vec![accepted(), Err("socket closed".to_string())], 1),
        (vec![accepted(), status("permission_ready")], 1),
    ] {
        let expected = queried(failed(UNKNOWN), queries, queries + 1);
        assert_eq!(run(script.clone(), queries), expected, "{script:?}");
    }
}

type Answers = HashMap<String, Removable>;

fn fields(package: Value, removable: Value, reason: Value, required_by: Value) -> Value {
    json!({
        "package": package,
        "removable": removable,
        "reason": reason,
        "required_by": required_by
    })
}

fn answer(package: &str, removable: bool, reason: &str, required_by: &[&str]) -> Value {
    fields(
        json!(package),
        json!(removable),
        json!(reason),
        json!(required_by),
    )
}

fn reply(entries: Vec<Value>) -> Reply {
    Ok(json!({ "packages": entries }))
}

fn unknown_answer() -> Removable {
    Removable::No {
        reason: Reason::Unknown,
        required_by: Vec::new(),
    }
}

fn can_remove(package: &str) -> (String, Removable) {
    (package.to_string(), Removable::Yes)
}

fn cannot_remove(package: &str, reason: Reason, required_by: &[&str]) -> (String, Removable) {
    (
        package.to_string(),
        Removable::No {
            reason,
            required_by: required_by.iter().map(|name| name.to_string()).collect(),
        },
    )
}

fn batch_unknown(package: &str) -> (String, Removable) {
    (package.to_string(), unknown_answer())
}

fn expected(entries: Vec<(String, Removable)>) -> Answers {
    entries.into_iter().collect()
}

fn all_yes(names: &[String]) -> Answers {
    let mut answers = Answers::new();
    for name in names {
        answers.insert(name.clone(), Removable::Yes);
    }
    answers
}

fn all_unknown(names: &[String]) -> Answers {
    let mut answers = Answers::new();
    for name in names {
        answers.insert(name.clone(), unknown_answer());
    }
    answers
}

fn ask(packages: &[String], script: Vec<Reply>) -> (Answers, Vec<Vec<String>>) {
    let mut batches = Vec::new();
    let mut script = script.into_iter();
    let answers = removable_in_batches(packages, |batch| {
        batches.push(batch.to_vec());
        script.next().expect("the script is used up")
    });
    assert!(script.next().is_none(), "the script was not used up");
    (answers, batches)
}

fn two_entries(second: Value) -> Reply {
    reply(vec![answer("a", true, "", &[]), second])
}

fn without(mut entry: Value, field: &str) -> Value {
    let _ = entry.as_object_mut().unwrap().remove(field);
    entry
}

#[test]
fn removable_answers_can_be_uninstalled() {
    let packages = vec!["yuos-app-example".to_string()];
    let script = vec![reply(vec![answer("yuos-app-example", true, "", &[])])];
    let (answers, batches) = ask(&packages, script);
    assert_eq!(batches, vec![vec!["yuos-app-example".to_string()]]);
    assert_eq!(answers, expected(vec![can_remove("yuos-app-example")]));
}

#[test]
fn removable_answers_every_reason() {
    let packages = vec![
        "pkg-component".to_string(),
        "pkg-required".to_string(),
        "pkg-essential".to_string(),
        "pkg-unknown".to_string(),
        "pkg-absent".to_string(),
    ];
    let entries = vec![
        answer("pkg-component", false, "component", &[]),
        answer("pkg-required", false, "required", &["desktop"]),
        answer("pkg-essential", false, "essential", &[]),
        answer("pkg-unknown", false, "unknown", &[]),
        answer("pkg-absent", false, "absent", &[]),
    ];
    let (answers, _) = ask(&packages, vec![reply(entries)]);
    let want = expected(vec![
        cannot_remove("pkg-component", Reason::Component, &[]),
        cannot_remove("pkg-required", Reason::Required, &["desktop"]),
        cannot_remove("pkg-essential", Reason::Essential, &[]),
        cannot_remove("pkg-unknown", Reason::Unknown, &[]),
        cannot_remove("pkg-absent", Reason::Absent, &[]),
    ]);
    assert_eq!(answers, want);
}

#[test]
fn required_by_keeps_the_backend_order() {
    let packages = vec!["helium-bin".to_string()];
    let order = ["yuos-app-browser", "desktop", "base"];
    let entry = answer("helium-bin", false, "required", &order);
    let script = vec![reply(vec![entry])];
    let (answers, _) = ask(&packages, script);
    let want = expected(vec![cannot_remove("helium-bin", Reason::Required, &order)]);
    assert_eq!(answers, want);
}

#[test]
fn every_invalid_reply_makes_the_whole_batch_unknown() {
    let packages = vec!["a".to_string(), "b".to_string()];
    let a_yes = answer("a", true, "", &[]);
    let b_yes = answer("b", true, "", &[]);
    let c_yes = answer("c", true, "", &[]);
    let missing_package = without(answer("b", true, "", &[]), "package");
    let missing_removable = without(answer("b", true, "", &[]), "removable");
    let missing_reason = without(answer("b", true, "", &[]), "reason");
    let missing_required_by = without(answer("b", true, "", &[]), "required_by");
    let package_type = fields(json!(7), json!(true), json!(""), json!([]));
    let removable_type = fields(json!("b"), json!("yes"), json!(""), json!([]));
    let reason_type = fields(json!("b"), json!(true), json!(7), json!([]));
    let required_by_type = fields(json!("b"), json!(true), json!(""), json!("desktop"));
    let required_by_item = fields(json!("b"), json!(true), json!(""), json!([7]));
    let not_an_array = Ok(json!({ "packages": "a" }));
    let too_many = reply(vec![a_yes.clone(), b_yes.clone(), c_yes.clone()]);
    let required_by_item_case = two_entries(required_by_item);
    let required_by_type_case = two_entries(required_by_type);
    let unknown_reason = two_entries(answer("b", false, "deprecated", &[]));
    let true_with_reason = two_entries(answer("b", true, "component", &[]));
    let true_with_required_by = two_entries(answer("b", true, "", &["desktop"]));
    let false_without_reason = two_entries(answer("b", false, "", &[]));
    let cases: Vec<(&str, Reply)> = vec![
        ("call failure", Err("broker is down".to_string())),
        ("reply is not an object", Ok(json!(["a", "b"]))),
        ("reply is null", Ok(Value::Null)),
        ("packages is missing", Ok(json!({}))),
        ("packages is not an array", not_an_array),
        ("too few entries", reply(vec![a_yes.clone()])),
        ("too many entries", too_many),
        ("wrong order", reply(vec![b_yes.clone(), a_yes.clone()])),
        ("entry is not an object", two_entries(json!("b"))),
        ("missing package", two_entries(missing_package)),
        ("missing removable", two_entries(missing_removable)),
        ("missing reason", two_entries(missing_reason)),
        ("missing required_by", two_entries(missing_required_by)),
        ("package is not a string", two_entries(package_type)),
        ("removable is not a bool", two_entries(removable_type)),
        ("reason is not a string", two_entries(reason_type)),
        ("required_by is not an array", required_by_type_case),
        ("required_by item is not a string", required_by_item_case),
        ("unknown reason", unknown_reason),
        ("removable true with a reason", true_with_reason),
        ("removable true with required_by", true_with_required_by),
        ("removable false without a reason", false_without_reason),
    ];
    let all_unknown = expected(vec![batch_unknown("a"), batch_unknown("b")]);
    for (label, script) in cases {
        let (answers, _) = ask(&packages, vec![script]);
        assert_eq!(answers, all_unknown, "{label}");
    }
}

#[test]
fn a_failed_batch_does_not_affect_the_other_batch() {
    let packages: Vec<String> = (0..513).map(|index| format!("pkg-{index:03}")).collect();
    let first = &packages[..QUERY_BATCH];
    let second = &packages[QUERY_BATCH..];
    let yes = |names: &[String]| -> Reply {
        let mut entries = Vec::new();
        for name in names {
            entries.push(answer(name, true, "", &[]));
        }
        reply(entries)
    };

    let script = vec![yes(first), Err("second batch failed".to_string())];
    let (answers, batches) = ask(&packages, script);
    assert_eq!(batches, vec![first.to_vec(), second.to_vec()]);
    let mut want = all_yes(first);
    want.insert(second[0].clone(), unknown_answer());
    assert_eq!(answers, want);

    let script = vec![Err("first batch failed".to_string()), yes(second)];
    let (answers, batches) = ask(&packages, script);
    assert_eq!(batches, vec![first.to_vec(), second.to_vec()]);
    let mut want = all_unknown(first);
    want.insert(second[0].clone(), Removable::Yes);
    assert_eq!(answers, want);
}

#[test]
fn duplicate_names_are_queried_once() {
    let packages = vec![
        "b".to_string(),
        "a".to_string(),
        "b".to_string(),
        "c".to_string(),
        "a".to_string(),
    ];
    let entries = vec![
        answer("b", true, "", &[]),
        answer("a", false, "absent", &[]),
        answer("c", true, "", &[]),
    ];
    let (answers, batches) = ask(&packages, vec![reply(entries)]);
    let want_batches = vec![vec!["b".to_string(), "a".to_string(), "c".to_string()]];
    assert_eq!(batches, want_batches);
    let want = expected(vec![
        can_remove("b"),
        cannot_remove("a", Reason::Absent, &[]),
        can_remove("c"),
    ]);
    assert_eq!(answers, want);
}

#[test]
fn an_empty_request_asks_nothing() {
    let answers = removable_in_batches(&[], |_| panic!("the backend must not be called"));
    assert!(answers.is_empty());
    assert!(removable(&[]).is_empty());
}

#[test]
fn a_path_has_an_owner_only_if_one_package_owns_it() {
    assert_eq!(sole_owner("editor"), Some("editor"));
    assert_eq!(sole_owner("libc6:amd64, libc6:i386"), Some("libc6"));
    assert_eq!(sole_owner("editor, viewer"), None);
    assert_eq!(sole_owner(""), None);
}

#[test]
fn a_receipt_does_not_settle_a_path_several_packages_own() {
    let path = |name: &str| PathBuf::from(format!("/usr/local/share/applications/{name}"));
    let paths = [
        path("one.desktop"),
        path("shared.desktop"),
        path("app.desktop"),
    ];
    let listing = "editor: /usr/local/share/applications/one.desktop
diversion by dash from: /usr/local/share/applications/app.desktop
editor, viewer: /usr/local/share/applications/shared.desktop
";
    let owners = resolve_owners(&paths, listing, || {
        vec![(
            "demo".into(),
            "yuos-app-demo".into(),
            vec![path("shared.desktop"), path("app.desktop")],
        )]
    });
    assert_eq!(owners.get(&paths[0]).map(String::as_str), Some("editor"));
    assert_eq!(owners.get(&paths[1]), None);
    assert_eq!(
        owners.get(&paths[2]).map(String::as_str),
        Some("yuos-app-demo")
    );
}
