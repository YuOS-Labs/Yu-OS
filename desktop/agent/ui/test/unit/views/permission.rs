use super::{App, Message, fl};
use crate::external::approval::{Answer as Sent, Body, Card, Failure, Message as Approval, Operation, Read, load, lost_bridge, submit, visible};
use crate::bridge_state::BridgeState;
use crate::external::{ExternalState, PendingPermission, Received, StreamChange, StreamUpdate, events, receive};
use crate::session::SessionState;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yuos_agent_protocol::{
    BridgeEndpoint, CURRENT_PROTOCOL_VERSION, ExternalEvent, ExternalPermissionDetails,
    ExternalPermissionOption, ExternalPermissionRequest, ExternalReview, ExternalReviewReason,
    ProtocolVersion, external_operation_sha256,
};

const SESSION: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";
const REQUEST: &str = "9f2c";

// M6.protocol.md §3.3. Keep the original bytes, including member order.
const BODY: &str = concat!(
    r#"{"tool_call_id":"call_7","kind":"execute","title":"Run command","fields":["#,
    r#"{"name":"input.command","value":"git status"},"#,
    r#"{"name":"input.cwd","value":"/home/me/project"}]}"#,
);
const DIGEST: &str = "ef4cd8679a14650a475014096e0abb25e44018ab87626982fdd0599debc7b556";
// §3.7, same operation with "git push" in place of "git status".
const UPDATED_DIGEST: &str = "930e2e59f66df3db8feb9675eba6f794c2a30489350321dff76eadfc402afb05";
const NO_FIELDS: &str = r#"{"tool_call_id":"call_7","kind":"execute","title":"Run command","fields":[]}"#;

fn sessions() -> SessionState {
    let mut state = SessionState::default();
    let remote = |id: &str| {
        serde_json::from_value(json!({
            "id": id, "agent": "fixture", "agent_name": "Fixture", "title": "Test",
            "cwd": "/fixture", "created_ms": 1, "updated_ms": 1
        }))
        .unwrap()
    };
    state.merge_external(vec![remote(SESSION), remote(OTHER)], Some(SESSION)).unwrap();
    state
}

fn phone(id: &str) -> ExternalPermissionRequest {
    serde_json::from_value(json!({
        "request_id": id, "title": "Run command",
        "options": [{"id": "once", "name": "Allow once", "kind": "allow_once"}],
        "review": "phone", "review_reason": [], "operation_json": BODY, "operation_sha256": DIGEST
    }))
    .unwrap()
}

fn with_body(title: &str, body: String) -> ExternalPermissionRequest {
    let mut request = phone(REQUEST);
    request.title = title.into();
    request.operation_sha256 = external_operation_sha256(&body);
    request.operation_json = Some(body);
    request
}

fn refusal(id: &str, name: &str) -> ExternalPermissionOption {
    ExternalPermissionOption { id: id.into(), name: name.into(), kind: "reject_once".into() }
}

fn emit(state: &mut SessionState, session: &str, event: ExternalEvent) {
    let wire = serde_json::to_vec(&event).unwrap();
    assert!(state.apply_external(session, serde_json::from_slice(&wire).unwrap()));
}

fn send(state: &mut SessionState, session: &str, request: ExternalPermissionRequest) {
    emit(state, session, ExternalEvent::PermissionRequest(request));
}

fn cards<'a>(state: &'a SessionState, id: &str) -> &'a [PendingPermission] {
    &state
        .iter()
        .filter_map(|s| s.external.as_ref())
        .find(|s| s.id == id)
        .expect("external session")
        .permissions
}

fn only_card<'a>(state: &'a SessionState, session: &str) -> &'a PendingPermission {
    let [card] = cards(state, session) else { panic!("expected exactly one pending request") };
    card
}

type Answer = (String, Option<String>);

fn answers(card: &PendingPermission) -> Vec<Answer> {
    App::permission_answers(card)
        .into_iter()
        .map(|(label, _, message)| match message {
            Message::ExternalPermission(answer) => {
                assert_eq!(answer.card.request_id, card.request_id);
                (label, answer.option_id)
            }
            other => panic!("unexpected permission button message: {other:?}"),
        })
        .collect()
}

fn decline() -> Answer {
    (fl!("external-decline"), None)
}

#[track_caller]
fn assert_decline_only(request: ExternalPermissionRequest) {
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let card = only_card(&state, SESSION);
    assert_eq!(card.request_id, REQUEST);
    assert_eq!(answers(card), [decline()]);
}

#[track_caller]
fn assert_allow_and_refusal(card: &PendingPermission, refusal: Answer) {
    assert_eq!(card.request_id, REQUEST);
    let shown = answers(card);
    assert!(shown.contains(&refusal), "missing refusal: {shown:?}");
    assert!(
        shown.contains(&("Allow once".into(), Some("once".into()))),
        "missing Allow once: {shown:?}"
    );
    assert_eq!(shown.len(), 2);
}

#[test]
fn permission_phone_keeps_a_separate_decline_or_the_agents_explicit_refusal() {
    let mut state = sessions();
    let mut explicit = phone("second");
    explicit.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, phone(REQUEST));
    send(&mut state, SESSION, explicit);
    let [first, second] = cards(&state, SESSION) else { panic!("expected both cards") };
    assert_eq!(first.request_id, REQUEST);
    assert_eq!(second.request_id, "second");
    assert!(answers(first).contains(&decline()));
    assert!(answers(second).contains(&("No thanks".into(), Some("no".into()))));
    assert!(!answers(second).contains(&decline()));
}

#[test]
fn permission_verified_phone_offers_allow_once_and_an_independent_decline() {
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    let card = only_card(&state, SESSION);
    assert_eq!(card.title, "Run command");
    assert_allow_and_refusal(card, decline());
}

#[test]
fn permission_missing_body_cannot_be_replaced_by_a_transcript_tool_call() {
    let mut state = sessions();
    for (id, command) in [("call_7", "git status"), ("call_8", "git diff")] {
        emit(&mut state, SESSION, ExternalEvent::ToolCall {
            id: id.into(), title: "Run command".into(), kind: "execute".into(),
            status: "pending".into(), input: json!({"command": command, "cwd": "/home/me/project"}),
        });
    }
    let mut request = phone(REQUEST);
    request.operation_json = None;
    send(&mut state, SESSION, request);
    assert_eq!(answers(only_card(&state, SESSION)), [decline()]);
}

#[test]
fn permission_malformed_or_incomplete_phone_body_is_unreviewable_even_with_its_own_digest() {
    for body in [
        BODY.trim_end_matches('}').to_owned(),
        BODY.replace(r#""value":"git status""#, r#""value":42"#),
        BODY.replace("call_7", ""),
        BODY.replace("]}", r#",{"name":"content.other","value":"{}"}]}"#),
        NO_FIELDS.into(),
    ] {
        assert_decline_only(with_body("Run command", body));
    }
}

// Two input fields precede the locations. Each é occupies two UTF-8 bytes.
const LOCATION: &str = r#",{"name":"location","value":"/fixture"}"#;

#[test]
fn permission_phone_cannot_exceed_any_review_limit_even_with_a_matching_digest() {
    let long_title = "é".repeat(512) + "x";
    let command_bytes = 32 * 1024 + 1 - BODY.len() + "git status".len();
    let fields = BODY.replace("]}", &(LOCATION.repeat(255) + "]}"));
    for body in [
        BODY.replace("call_7", &("é".repeat(128) + "x")),
        BODY.replace("execute", &("é".repeat(32) + "x")),
        BODY.replace("git status", &"x".repeat(command_bytes)),
        fields,
    ] {
        assert_decline_only(with_body("Run command", body));
    }
    assert_decline_only(with_body(&long_title, BODY.replace("Run command", &long_title)));
}

#[test]
fn permission_phone_at_all_five_limits_is_still_reviewable() {
    let title = "é".repeat(512);
    let body = BODY
        .replace("call_7", &"é".repeat(128))
        .replace("execute", &"é".repeat(32))
        .replace("Run command", &title)
        .replace("]}", &(LOCATION.repeat(254) + "]}"));
    let command_bytes = 32 * 1024 - body.len() + "git status".len();
    let full = body.replace("git status", &"x".repeat(command_bytes));
    let mut state = sessions();
    send(&mut state, SESSION, with_body(&title, full));
    let card = only_card(&state, SESSION);
    assert_eq!(card.title, title);
    assert_allow_and_refusal(card, decline());
}

#[test]
fn permission_phone_title_must_match_the_hashed_operation() {
    let mut request = phone(REQUEST);
    request.title = "Read file".into();
    assert_decline_only(request);
}

#[test]
fn permission_phone_digest_is_checked_against_the_exact_received_bytes() {
    let mut request = phone(REQUEST);
    request.operation_json = Some(BODY.replace(r#""git status""#, r#""git\u0020status""#));
    assert_decline_only(request);
}

#[test]
fn permission_updated_command_with_the_previous_digest_loses_allow() {
    let mut state = sessions();
    let mut request = phone(REQUEST);
    request.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, request.clone());
    request.operation_json = Some(BODY.replace("git status", "git push"));
    send(&mut state, SESSION, request);
    let card = only_card(&state, SESSION);
    assert_eq!(card.request_id, REQUEST);
    assert_eq!(card.title, "Run command");
    assert_eq!(answers(card), [("No thanks".into(), Some("no".into()))]);
}

#[test]
fn permission_updated_command_with_its_own_digest_allows_and_keeps_explicit_refusal() {
    let mut state = sessions();
    let mut request = phone(REQUEST);
    request.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, request.clone());
    request.operation_json = Some(BODY.replace("git status", "git push"));
    request.operation_sha256 = UPDATED_DIGEST.into();
    send(&mut state, SESSION, request);
    assert_allow_and_refusal(only_card(&state, SESSION), ("No thanks".into(), Some("no".into())));
}

#[test]
fn permission_computer_waiting_for_details_and_none_discard_the_previous_phone_review() {
    for (review, command_bytes) in [
        (ExternalReview::Computer, 40 * 1024),
        (ExternalReview::None, 1024 * 1024),
    ] {
        let mut state = sessions();
        let mut request = phone(REQUEST);
        send(&mut state, SESSION, request.clone());
        let full = BODY.replace("git status", &"x".repeat(command_bytes));
        request.review = review;
        request.review_reason = vec![ExternalReviewReason::TooLong];
        request.operation_sha256 = external_operation_sha256(&full);
        request.operation_json = None;
        send(&mut state, SESSION, request);
        let card = only_card(&state, SESSION);
        assert_eq!(card.request_id, REQUEST);
        assert_eq!(answers(card), [decline()], "{review:?}");
    }
}

#[test]
fn permission_computer_missing_details_keeps_explicit_refusal_before_fetch() {
    let mut state = sessions();
    let mut request = phone(REQUEST);
    request.review = ExternalReview::Computer;
    request.review_reason = vec![ExternalReviewReason::MissingDetails];
    request.operation_sha256 = external_operation_sha256(NO_FIELDS);
    request.operation_json = None;
    request.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, request);
    assert_eq!(answers(only_card(&state, SESSION)), [("No thanks".into(), Some("no".into()))]);
}

#[test]
fn permission_unexpected_inline_body_cannot_override_computer_or_none() {
    for review in [ExternalReview::Computer, ExternalReview::None] {
        let mut request = phone(REQUEST);
        request.review = review;
        request.review_reason = vec![ExternalReviewReason::TooLong];
        assert_decline_only(request);
    }
}

#[test]
fn permission_replacement_preserves_order_removes_old_choices_and_is_scoped_to_the_session() {
    let mut state = sessions();
    let mut original = phone(REQUEST);
    original.options.push(refusal("old", "Old refusal"));
    send(&mut state, SESSION, original.clone());
    send(&mut state, OTHER, original);
    send(&mut state, SESSION, phone("second"));
    let other_before = answers(only_card(&state, OTHER));
    assert!(other_before.contains(&("Old refusal".into(), Some("old".into()))));

    let mut replacement = with_body("New command", BODY.replace("Run command", "New command"));
    let new = refusal("new", "New refusal");
    replacement.options.push(new.clone());
    send(&mut state, SESSION, replacement);

    let [first, second] = cards(&state, SESSION) else { panic!("expected exactly two cards") };
    assert_eq!(first.request_id, REQUEST);
    assert_eq!(first.title, "New command");
    assert!(first.options.contains(&new));
    assert!(!first.options.iter().any(|option| option.id == "old"));
    assert!(answers(first).contains(&("New refusal".into(), Some("new".into()))));
    assert!(!answers(first).iter().any(|(_, id)| id.as_deref() == Some("old")));
    assert_eq!(second.request_id, "second");
    assert_eq!(second.title, "Run command");
    assert!(answers(second).contains(&decline()));
    let other = only_card(&state, OTHER);
    assert_eq!(other.request_id, REQUEST);
    assert_eq!(other.title, "Run command");
    assert_eq!(answers(other), other_before);
}

#[test]
fn permission_resolved_and_reset_remove_only_the_target_sessions_pending_requests() {
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    send(&mut state, SESSION, phone("second"));
    send(&mut state, OTHER, phone(REQUEST));
    assert_eq!(cards(&state, SESSION).len(), 2);
    let before = answers(only_card(&state, OTHER));

    emit(&mut state, SESSION, ExternalEvent::PermissionResolved { request_id: REQUEST.into() });
    assert_eq!(only_card(&state, SESSION).request_id, "second");
    assert_eq!(answers(only_card(&state, OTHER)), before);
    send(&mut state, SESSION, phone("third"));
    assert_eq!(cards(&state, SESSION).len(), 2);
    emit(&mut state, SESSION, ExternalEvent::Reset);
    assert!(cards(&state, SESSION).is_empty());
    let mut replay = phone(REQUEST);
    replay.operation_json = None;
    send(&mut state, SESSION, replay);
    assert_eq!(answers(only_card(&state, SESSION)), [decline()]);
    let other = only_card(&state, OTHER);
    assert_eq!(other.request_id, REQUEST);
    assert_eq!(answers(other), before);
}

// ------------------------------------------------ reading, showing, answering

fn external(state: &mut SessionState) -> &mut ExternalState {
    state.external_mut(SESSION).unwrap()
}

/// A request to review on the computer, and the whole operation behind it.
fn computer(title: &str, body: &str, reason: ExternalReviewReason) -> (ExternalPermissionRequest, ExternalPermissionDetails) {
    let mut request = with_body(title, body.into());
    request.review = ExternalReview::Computer;
    request.review_reason = vec![reason];
    request.operation_json = None;
    let details = ExternalPermissionDetails {
        request_id: request.request_id.clone(),
        review: request.review,
        review_reason: request.review_reason.clone(),
        operation_json: Some(body.into()),
        operation_sha256: request.operation_sha256.clone(),
    };
    (request, details)
}

fn read_one(state: &mut SessionState) -> Read {
    let reads = external(state).approvals_to_read();
    let [read] = reads.as_slice() else { panic!("expected one read: {reads:?}") };
    read.clone()
}

fn loaded(state: &mut SessionState, read: &Read, result: Result<ExternalPermissionDetails, Failure>) {
    external(state).update_approval(Approval::Loaded(read.clone(), result));
}

fn answered(state: &mut SessionState, card: &Card, result: Result<(), Failure>) {
    external(state).update_approval(Approval::Answered(card.clone(), result));
}

fn settle(state: &mut SessionState) {
    external(state).settle_approvals();
}

/// What pressing the button for `option` on the card at `index` sends.
fn press(state: &SessionState, index: usize, option: Option<&str>) -> Sent {
    App::permission_answers(&cards(state, SESSION)[index])
        .into_iter()
        .find_map(|(_, _, message)| match message {
            Message::ExternalPermission(answer) if answer.option_id.as_deref() == option => Some(answer),
            _ => None,
        })
        .expect("the card offers this answer")
}

fn shown(card: &PendingPermission) -> &Operation {
    let Body::Shown(operation) = &card.body else { panic!("nothing to review: {:?}", card.body) };
    operation
}

fn can_allow(state: &SessionState) -> bool {
    answers(&cards(state, SESSION)[0]).iter().any(|(_, id)| id.as_deref() == Some("once"))
}

fn field(name: &str, value: &str) -> (String, String) {
    (name.into(), value.into())
}

#[test]
fn permission_computer_full_text_replaces_the_shortened_title_and_allows_its_digest() {
    let title = "t".repeat(2000);
    let body = BODY.replace("Run command", &title).replace("git status", &"x".repeat(40 * 1024));
    let preview = format!("{}…", "t".repeat(1021));
    let (request, details) = computer(&preview, &body, ExternalReviewReason::TooLong);
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let card = read_one(&mut state);
    assert!(external(&mut state).approvals_to_read().is_empty(), "one read per card");
    assert!(!can_allow(&state));
    loaded(&mut state, &card, Ok(details));

    let shown_card = only_card(&state, SESSION);
    assert_eq!(shown_card.heading(), title);
    let operation = shown(shown_card);
    assert_eq!(operation.fields[0], field("input.command", &"x".repeat(40 * 1024)));
    assert_eq!(operation.fields[1], field("input.cwd", "/home/me/project"));
    assert!(!operation.incomplete);
    settle(&mut state);
    let allow = press(&state, 0, Some("once"));
    assert_eq!(
        external(&mut state).decide(&allow),
        Some(json!({"request_id": REQUEST, "option_id": "once", "operation_sha256": external_operation_sha256(&body)}))
    );
}

#[test]
fn permission_incomplete_operations_say_so_list_every_value_and_can_be_allowed() {
    let repeated = r#"{"tool_call_id":"","kind":"","title":"Run command","fields":[{"name":"input.b","value":""},{"name":"location","value":"/a"},{"name":"location","value":"/a"}]}"#;
    for (body, reason, fields) in [
        (NO_FIELDS, ExternalReviewReason::MissingDetails, vec![]),
        (repeated, ExternalReviewReason::MissingToolCall, vec![field("input.b", ""), field("location", "/a"), field("location", "/a")]),
    ] {
        let mut state = sessions();
        let (request, details) = computer("Run command", body, reason);
        send(&mut state, SESSION, request);
        let card = read_one(&mut state);
        loaded(&mut state, &card, Ok(details));
        let operation = shown(only_card(&state, SESSION));
        assert!(operation.incomplete);
        assert_eq!(operation.fields, fields);
        assert_allow_and_refusal(only_card(&state, SESSION), decline());
    }
}

#[test]
fn permission_full_text_that_is_not_the_requested_operation_can_only_be_read_again() {
    let body = BODY.replace("git status", &"x".repeat(40 * 1024));
    let (request, good) = computer("Run command", &body, ExternalReviewReason::TooLong);
    let other = body.replace("/home/me/project", "/home/me/other");
    let bad = [
        ExternalPermissionDetails { operation_json: Some(other.clone()), ..good.clone() },
        ExternalPermissionDetails { operation_sha256: external_operation_sha256(&other), operation_json: Some(other), ..good.clone() },
        ExternalPermissionDetails { request_id: "second".into(), ..good.clone() },
        ExternalPermissionDetails { review: ExternalReview::Phone, ..good.clone() },
        ExternalPermissionDetails { operation_json: None, ..good.clone() },
    ];
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let mut card = read_one(&mut state);
    for result in bad.into_iter().map(Ok).chain([Err(Failure::Offline)]) {
        loaded(&mut state, &card, result);
        assert_eq!(answers(only_card(&state, SESSION)), [decline()]);
        assert!(matches!(only_card(&state, SESSION).body, Body::Failed(_)));
        assert!(external(&mut state).approvals_to_read().is_empty(), "only the user retries");
        external(&mut state).update_approval(Approval::Retry(card.card.clone()));
        card = read_one(&mut state);
    }
    loaded(&mut state, &card, Ok(good));
    assert!(can_allow(&state));

    let (request, details) = computer("Read file", &body, ExternalReviewReason::TooLong);
    send(&mut state, SESSION, request);
    let card = read_one(&mut state);
    loaded(&mut state, &card, Ok(details));
    assert!(!can_allow(&state), "a title that is no preview of the full one");
}

#[test]
fn permission_late_full_text_and_failures_do_not_touch_a_changed_or_replayed_card() {
    let body = BODY.replace("git status", &"x".repeat(40 * 1024));
    let (request, details) = computer("Run command", &body, ExternalReviewReason::TooLong);
    let mut state = sessions();
    send(&mut state, SESSION, request.clone());
    let old = read_one(&mut state);
    let (changed, _) = computer("Run command", &body.replace("/home/me/project", "/"), ExternalReviewReason::TooLong);
    send(&mut state, SESSION, changed);
    loaded(&mut state, &old, Ok(details.clone()));
    assert!(!can_allow(&state));
    let current = read_one(&mut state);
    assert_ne!(old, current);

    for result in [Err(Failure::NotPending), Err(Failure::Offline)] {
        loaded(&mut state, &old, result);
        assert_eq!(only_card(&state, SESSION).body, Body::Reading(current.number));
    }
    emit(&mut state, SESSION, ExternalEvent::Reset);
    send(&mut state, SESSION, request);
    loaded(&mut state, &current, Ok(details.clone()));
    assert!(!can_allow(&state), "the replayed card reads for itself");
    let replayed = read_one(&mut state);
    loaded(&mut state, &replayed, Ok(details));
    assert!(can_allow(&state));
    let gone = read_one_after_retry(&mut state, &replayed.card);
    assert!(gone.is_none(), "a shown card needs no retry");
}

fn read_one_after_retry(state: &mut SessionState, card: &Card) -> Option<Read> {
    external(state).update_approval(Approval::Retry(card.clone()));
    external(state).approvals_to_read().pop()
}

#[test]
fn permission_a_card_that_is_gone_when_read_disappears_with_a_notice() {
    let (request, _) = computer("Run command", NO_FIELDS, ExternalReviewReason::MissingDetails);
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let card = read_one(&mut state);
    loaded(&mut state, &card, Err(Failure::NotPending));
    assert!(cards(&state, SESSION).is_empty());
    assert_eq!(external(&mut state).notice, Some(fl!("external-approval-handled")));
    external(&mut state).update_approval(Approval::Dismiss(SESSION.into()));
    assert_eq!(external(&mut state).notice, None);
}

#[test]
fn permission_control_characters_are_written_out_only_for_display() {
    assert_eq!(visible("a\tb\nc"), "a\tb\nc");
    assert_eq!(visible("\u{1b}[2K\r\u{7f}\u{85}"), r"\u{001B}[2K\u{000D}\u{007F}\u{0085}");
    for ch in ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}'] {
        assert_eq!(visible(&format!("x{ch}")), format!("x\\u{{{:04X}}}", ch as u32));
    }
    let body = BODY
        .replace("Run command", r"Run \u202ecommand")
        .replace("git status", r"git\r\u001b[2Kstatus\n\tend")
        .replace("input.cwd", r"input.\u2066cwd");
    let mut request = with_body("Run \u{202e}command", body.clone());
    request.options[0].name = "Allow\u{202e} once".into();
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let card = only_card(&state, SESSION);
    assert_eq!(card.heading(), r"Run \u{202E}command");
    assert_eq!(shown(card).fields, [
        field("input.command", "git\\u{000D}\\u{001B}[2Kstatus\n\tend"),
        field(r"input.\u{2066}cwd", "/home/me/project"),
    ]);
    assert_eq!(answers(card)[0].0, r"Allow\u{202E} once");
    let allow = press(&state, 0, Some("once"));
    assert_eq!(allow.operation_sha256, Some(external_operation_sha256(&body)));
}

#[test]
fn permission_only_the_first_press_on_the_current_card_sends_a_decision() {
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    send(&mut state, SESSION, phone("second"));
    let early = press(&state, 0, Some("once"));
    assert_eq!(external(&mut state).decide(&early), None, "the card has only just appeared");
    settle(&mut state);
    let stale = press(&state, 0, Some("once"));
    let stale_decline = press(&state, 0, None);
    let mut changed = with_body("Run command", BODY.replace("git status", "git push"));
    changed.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, changed);
    settle(&mut state);
    assert_eq!(external(&mut state).decide(&stale), None);
    assert_eq!(external(&mut state).decide(&stale_decline), None);

    let refuse = press(&state, 0, Some("no"));
    let allow = press(&state, 0, Some("once"));
    let mut forged = allow.clone();
    forged.operation_sha256 = Some(DIGEST.into());
    assert_eq!(external(&mut state).decide(&forged), None);
    forged.operation_sha256 = None;
    assert_eq!(external(&mut state).decide(&forged), None);
    assert_eq!(
        external(&mut state).decide(&allow),
        Some(json!({"request_id": REQUEST, "option_id": "once", "operation_sha256": UPDATED_DIGEST}))
    );
    assert_eq!(external(&mut state).decide(&allow), None, "pressed twice");
    assert_eq!(external(&mut state).decide(&refuse), None, "already answering");

    answered(&mut state, &allow.card, Ok(()));
    assert_eq!(only_card(&state, SESSION).request_id, "second");
    let moved = press(&state, 0, Some("once"));
    assert_eq!(external(&mut state).decide(&moved), None, "a double click must not reach the next card");
    let refuse = press(&state, 0, None);
    assert_eq!(external(&mut state).decide(&refuse), None, "nor decline it");
    settle(&mut state);
    assert_eq!(external(&mut state).decide(&refuse), Some(json!({"request_id": "second", "option_id": null})));
}

#[test]
fn permission_an_option_id_shared_with_an_allowance_is_no_refusal() {
    let mut request = phone(REQUEST);
    request.options.push(refusal("once", "Reject"));
    let mut unread = request.clone();
    unread.operation_json = None;
    assert_decline_only(unread);
    // Nor does the ID mean an allowance once the operation is shown.
    assert_decline_only(request.clone());
    request.options[1] = ExternalPermissionOption { kind: "allow_always".into(), ..request.options[0].clone() };
    assert_decline_only(request.clone());

    // Options with an ID of their own still work next to an ambiguous one.
    request.options.push(ExternalPermissionOption { id: "yes".into(), name: "Yes".into(), kind: "allow_once".into() });
    request.options.push(refusal("no", "No thanks"));
    let mut state = sessions();
    send(&mut state, SESSION, request);
    assert_eq!(answers(only_card(&state, SESSION)), [("Yes".into(), Some("yes".into())), ("No thanks".into(), Some("no".into()))]);
    let refuse = press(&state, 0, Some("no"));
    assert_eq!(external(&mut state).decide(&refuse), Some(json!({"request_id": REQUEST, "option_id": "no"})));
}

#[test]
fn permission_a_double_click_never_answers_the_card_that_takes_the_place() {
    // A request that is alone can be declined at once.
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    let first = press(&state, 0, None);
    assert!(external(&mut state).decide(&first).is_some());
    answered(&mut state, &first.card, Ok(()));
    // The next request appears where the first one was.
    let mut next = phone("second");
    next.options.push(refusal("no", "No thanks"));
    send(&mut state, SESSION, next);
    let refuse = press(&state, 0, Some("no"));
    assert_eq!(external(&mut state).decide(&refuse), None);
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(external(&mut state).decide(&refuse).is_some(), "the pause ends by itself");

    // A lost answer: the second click must not send it again.
    answered(&mut state, &refuse.card, Err(Failure::Offline));
    assert_eq!(external(&mut state).decide(&refuse), None);
    settle(&mut state);
    assert!(external(&mut state).decide(&refuse).is_some());
}

#[test]
fn permission_failed_answers_follow_the_error_and_stay_with_their_card() {
    let sent = |state: &mut SessionState| {
        send(state, SESSION, phone(REQUEST));
        send(state, SESSION, phone("second"));
        settle(state);
        let answer = press(state, 0, Some("once"));
        assert!(external(state).decide(&answer).is_some());
        answer.card
    };
    let mut state = sessions();
    let card = sent(&mut state);
    answered(&mut state, &card, Err(Failure::Changed));
    assert!(!can_allow(&state));
    assert_eq!(read_one(&mut state).card, card, "the operation is read again");

    let mut state = sessions();
    let card = sent(&mut state);
    answered(&mut state, &card, Err(Failure::TooLong));
    assert_eq!(answers(&cards(&state, SESSION)[0]), [decline()]);
    assert_eq!(cards(&state, SESSION)[0].body, Body::TooLong);

    let mut state = sessions();
    let card = sent(&mut state);
    answered(&mut state, &card, Err(Failure::Rejected));
    assert!(can_allow(&state) && !cards(&state, SESSION)[0].sending);
    assert_eq!(cards(&state, SESSION)[0].problem, Some(fl!("external-approval-failed")));

    let mut state = sessions();
    let card = sent(&mut state);
    send(&mut state, SESSION, phone(REQUEST));
    for late in [Failure::Changed, Failure::TooLong, Failure::Rejected] {
        answered(&mut state, &card, Err(late));
        assert!(can_allow(&state) && cards(&state, SESSION)[0].problem.is_none());
    }
    answered(&mut state, &card, Err(Failure::NotPending));
    assert_eq!(only_card(&state, SESSION).request_id, "second");
    assert_eq!(external(&mut state).notice, Some(fl!("external-approval-handled")));
    assert!(state.external_mut(OTHER).unwrap().notice.is_none());
}

#[test]
fn permission_a_lost_reply_is_checked_and_never_sent_again() {
    let lost = || {
        let mut state = sessions();
        send(&mut state, SESSION, phone(REQUEST));
        settle(&mut state);
        let answer = press(&state, 0, Some("once"));
        assert!(external(&mut state).decide(&answer).is_some());
        (state, answer.card)
    };
    let details = ExternalPermissionDetails {
        request_id: REQUEST.into(), review: ExternalReview::Phone, review_reason: vec![],
        operation_json: Some(BODY.into()), operation_sha256: DIGEST.into(),
    };
    // Still pending: the user decides whether to answer again.
    let (mut state, card) = lost();
    answered(&mut state, &card, Err(Failure::Offline));
    let check = read_one(&mut state);
    assert_eq!(check.card, card);
    loaded(&mut state, &check, Ok(details));
    assert!(can_allow(&state) && !only_card(&state, SESSION).sending);
    assert_eq!(only_card(&state, SESSION).problem, Some(fl!("external-approval-unconfirmed")));

    // The bridge was unreachable for the check too; the new log no longer has the request.
    let (mut state, card) = lost();
    answered(&mut state, &card, Err(Failure::Offline));
    let check = read_one(&mut state);
    loaded(&mut state, &check, Err(Failure::Offline));
    emit(&mut state, SESSION, ExternalEvent::Reset);
    let check = read_one(&mut state);
    assert_eq!((check.card.request_id.as_str(), check.card.serial), (REQUEST, 0));
    loaded(&mut state, &check, Err(Failure::NotPending));
    assert_eq!(external(&mut state).notice, Some(fl!("external-approval-handled")));

    // The log restarted before the reply was lost.
    let (mut state, card) = lost();
    emit(&mut state, SESSION, ExternalEvent::Reset);
    assert!(external(&mut state).approvals_to_read().is_empty());
    answered(&mut state, &card, Err(Failure::Offline));
    assert_eq!(read_one(&mut state).card.serial, 0);
}

/// A bridge on the loopback that serves one reply per connection and returns
/// the request it got. An empty reply drops the connection.
async fn bridge(reply: String) -> (BridgeEndpoint, tokio::task::JoinHandle<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = BridgeEndpoint {
        port: listener.local_addr().unwrap().port(),
        token: "fixture-token".into(),
        protocol_version: ProtocolVersion::CURRENT,
        min_protocol_version: ProtocolVersion::CURRENT,
    };
    let served = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let text = String::from_utf8_lossy(&request).to_lowercase();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head.lines().find_map(|line| line.strip_prefix("content-length: "));
                if body.len() >= length.map_or(0, |length| length.parse().unwrap()) {
                    break;
                }
            }
            assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
        }
        stream.write_all(reply.as_bytes()).await.unwrap();
        drop(stream);
        let again = tokio::time::timeout(std::time::Duration::from_millis(300), listener.accept()).await;
        assert!(again.is_err(), "the request was sent again");
        String::from_utf8(request).unwrap()
    });
    (endpoint, served)
}

fn reply(status: &str, version: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nx-yuos-agent-protocol-version: {version}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn target(id: &str) -> Card {
    Card { session: SESSION.into(), request_id: id.into(), serial: 7 }
}

fn reading(id: &str) -> Read {
    Read { card: target(id), number: 8 }
}

#[tokio::test]
async fn permission_full_text_is_read_from_the_versioned_local_route() {
    let (_, details) = computer("Run command", NO_FIELDS, ExternalReviewReason::MissingDetails);
    let body = serde_json::to_string(&details).unwrap();
    let (endpoint, served) = bridge(reply("200 OK", CURRENT_PROTOCOL_VERSION, &body)).await;
    let Approval::Loaded(card, Ok(got)) = load(endpoint, reading("9f/2c")).await else { panic!("expected the details") };
    assert_eq!((card, got), (reading("9f/2c"), details));
    let request = served.await.unwrap();
    assert!(request.starts_with(&format!("GET /api/external-agents/sessions/{SESSION}/permissions/9f%2F2c HTTP/1.1")));
    let head = request.to_lowercase();
    assert!(head.contains("authorization: bearer fixture-token"));
    assert!(head.contains(&format!("x-yuos-agent-protocol-version: {CURRENT_PROTOCOL_VERSION}")));

    let (endpoint, _served) = bridge(reply("200 OK", CURRENT_PROTOCOL_VERSION - 1, &body)).await;
    assert!(matches!(load(endpoint, reading(REQUEST)).await, Approval::Loaded(_, Err(Failure::Offline))));
}

#[tokio::test]
async fn permission_decisions_are_posted_once_and_errors_keep_their_meaning() {
    let error = |status: &str, code: &str| {
        reply(status, CURRENT_PROTOCOL_VERSION, &json!({"error": "fixture", "code": code}).to_string())
    };
    let cases = [
        (reply("204 No Content", CURRENT_PROTOCOL_VERSION, ""), Ok(())),
        (error("409 Conflict", "approval_changed"), Err(Failure::Changed)),
        (error("409 Conflict", "approval_too_long"), Err(Failure::TooLong)),
        (error("404 Not Found", "approval_not_pending"), Err(Failure::NotPending)),
        (error("400 Bad Request", "invalid_request"), Err(Failure::Rejected)),
        (error("409 Conflict", "from_the_future"), Err(Failure::Rejected)),
        (error("401 Unauthorized", "unauthorized"), Err(Failure::Offline)),
        (error("500 Internal Server Error", "internal"), Err(Failure::Unknown)),
    ];
    let decision = json!({"request_id": REQUEST, "option_id": "once", "operation_sha256": DIGEST});
    for (reply, expected) in cases {
        let (endpoint, served) = bridge(reply).await;
        let Approval::Answered(card, result) = submit(endpoint, target(REQUEST), decision.clone()).await else {
            panic!("expected an answer")
        };
        assert_eq!((card, result), (target(REQUEST), expected));
        let request = served.await.unwrap();
        assert!(request.starts_with(&format!("POST /api/external-agents/sessions/{SESSION}/permission HTTP/1.1")));
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), decision);
    }
    let (endpoint, served) = bridge(String::new()).await;
    let lost = submit(endpoint, target(REQUEST), decision).await;
    assert!(matches!(lost, Approval::Answered(_, Err(Failure::Offline))));
    served.await.unwrap();
}

#[test]
fn permission_cards_build_in_every_state() {
    let mut state = sessions();
    let (request, _) = computer("Run command", NO_FIELDS, ExternalReviewReason::MissingDetails);
    for mut request in [phone("a"), request, { let mut none = phone("c"); none.review = ExternalReview::None; none }] {
        request.request_id.push('x');
        send(&mut state, SESSION, request);
    }
    assert!(App::permission_cards(external(&mut state)).is_some());
    emit(&mut state, SESSION, ExternalEvent::Reset);
    assert!(App::permission_cards(external(&mut state)).is_none());
    external(&mut state).notice = Some("Handled".into());
    assert!(App::permission_cards(external(&mut state)).is_some());
}

/// A state whose only request was answered without a reply, after which the log
/// restarted without it.
fn unconfirmed_without_a_card() -> SessionState {
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    let answer = press(&state, 0, None);
    assert!(external(&mut state).decide(&answer).is_some());
    emit(&mut state, SESSION, ExternalEvent::Reset);
    answered(&mut state, &answer.card, Err(Failure::Offline));
    state
}

fn phone_details() -> ExternalPermissionDetails {
    ExternalPermissionDetails {
        request_id: REQUEST.into(), review: ExternalReview::Phone, review_reason: vec![],
        operation_json: Some(BODY.into()), operation_sha256: DIGEST.into(),
    }
}

#[test]
fn permission_an_unconfirmed_answer_is_asked_about_until_the_bridge_replies() {
    let mut state = unconfirmed_without_a_card();
    let first = read_one(&mut state);
    assert_eq!(first.card, Card { session: SESSION.into(), request_id: REQUEST.into(), serial: 0 });
    assert_eq!(external(&mut state).unconfirmed_answers(), Some(false));
    loaded(&mut state, &first, Err(Failure::Offline));
    assert!(external(&mut state).approvals_to_read().is_empty(), "no loop while the bridge is away");
    assert_eq!(external(&mut state).unconfirmed_answers(), Some(true));
    assert!(App::permission_cards(external(&mut state)).is_some());

    // The user retries, and it fails again.
    external(&mut state).update_approval(Approval::Recheck(SESSION.into()));
    let second = read_one(&mut state);
    loaded(&mut state, &second, Err(Failure::Unknown));
    // The next connection asks once more; earlier replies no longer count.
    emit(&mut state, SESSION, ExternalEvent::Reset);
    let third = read_one(&mut state);
    assert_eq!(third.card, first.card);
    loaded(&mut state, &second, Err(Failure::NotPending));
    let mut other = phone_details();
    other.request_id = "second".into();
    loaded(&mut state, &third, Ok(other));
    assert_eq!(external(&mut state).unconfirmed_answers(), Some(true), "about another request");
    external(&mut state).update_approval(Approval::Recheck(SESSION.into()));
    let last = read_one(&mut state);
    loaded(&mut state, &last, Err(Failure::NotPending));
    assert_eq!(external(&mut state).unconfirmed_answers(), None);
    assert_eq!(external(&mut state).notice, Some(fl!("external-approval-handled")));
    assert_eq!(state.external_mut(OTHER).unwrap().unconfirmed_answers(), None);

    // Still pending: its own card stays, and nothing is left to ask.
    let mut state = unconfirmed_without_a_card();
    send(&mut state, SESSION, phone(REQUEST));
    let check = read_one(&mut state);
    loaded(&mut state, &check, Ok(phone_details()));
    assert_eq!(external(&mut state).unconfirmed_answers(), None);
    assert!(can_allow(&state));
}

#[test]
fn permission_a_read_from_before_the_answer_confirms_nothing() {
    let body = BODY.replace("git status", &"x".repeat(40 * 1024));
    let (request, details) = computer("Run command", &body, ExternalReviewReason::TooLong);
    for early in [Ok(details.clone()), Err(Failure::NotPending), Err(Failure::Offline)] {
        let mut state = sessions();
        send(&mut state, SESSION, request.clone());
        let before = read_one(&mut state);
        let answer = press(&state, 0, None);
        assert!(external(&mut state).decide(&answer).is_some());
        assert!(external(&mut state).approvals_to_read().is_empty(), "the answer comes first");
        loaded(&mut state, &before, early.clone());
        assert!(only_card(&state, SESSION).sending && !can_allow(&state));

        answered(&mut state, &answer.card, Err(Failure::Offline));
        let after = read_one(&mut state);
        assert_eq!(after.card, before.card);
        assert_ne!(after.number, before.number);
        loaded(&mut state, &before, early);
        assert_eq!(only_card(&state, SESSION).body, Body::Reading(after.number));
        // Still unconfirmed: a restart of the log asks about it.
        let mut restarted = state;
        emit(&mut restarted, SESSION, ExternalEvent::Reset);
        assert_eq!(read_one(&mut restarted).card.serial, 0);
    }

    // The later read has the last word.
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let before = read_one(&mut state);
    let answer = press(&state, 0, None);
    assert!(external(&mut state).decide(&answer).is_some());
    answered(&mut state, &answer.card, Err(Failure::Offline));
    let after = read_one(&mut state);
    loaded(&mut state, &after, Ok(details));
    loaded(&mut state, &before, Err(Failure::Offline));
    assert!(can_allow(&state));
}

#[tokio::test]
async fn permission_a_restarted_bridge_is_found_again_and_only_asked() {
    // The old endpoint takes the answer and dies.
    let (old, old_served) = bridge(String::new()).await;
    let mut connection = BridgeState::connecting();
    connection.connected(old.clone());
    let mut state = sessions();
    send(&mut state, SESSION, phone(REQUEST));
    settle(&mut state);
    let answer = press(&state, 0, Some("once"));
    let decision = external(&mut state).decide(&answer).unwrap();
    let lost = submit(old.clone(), answer.card, decision).await;
    assert!(old_served.await.unwrap().starts_with("POST "));
    assert!(lost_bridge(&mut connection, &old, &lost), "look for the bridge again");
    assert!(connection.is_connecting());
    assert!(!lost_bridge(&mut connection, &old, &lost), "once");
    external(&mut state).update_approval(lost.clone());
    let check = read_one(&mut state);
    loaded(&mut state, &check, Err(Failure::Offline));

    // The restarted bridge has another port and token, and no such request.
    let gone = json!({"error": "fixture", "code": "approval_not_pending"}).to_string();
    let (mut new, served) = bridge(reply("404 Not Found", CURRENT_PROTOCOL_VERSION, &gone)).await;
    new.token = "restarted-token".into();
    connection.connected(new.clone());
    assert!(!lost_bridge(&mut connection, &old, &lost), "a late failure of the old endpoint");
    assert_eq!(connection.endpoint(), Some(&new));
    assert!(!connection.is_connecting());

    emit(&mut state, SESSION, ExternalEvent::Reset);
    let check = read_one(&mut state);
    let result = load(connection.endpoint().unwrap().clone(), check).await;
    assert!(!lost_bridge(&mut connection, &new, &result), "the bridge did answer");
    external(&mut state).update_approval(result);
    let request = served.await.unwrap();
    assert!(request.starts_with(&format!("GET /api/external-agents/sessions/{SESSION}/permissions/{REQUEST} ")));
    assert!(request.to_lowercase().contains("authorization: bearer restarted-token"));
    assert!(cards(&state, SESSION).is_empty());
    assert_eq!(external(&mut state).notice, Some(fl!("external-approval-handled")));
}

#[test]
fn permission_a_failed_read_shows_a_short_text_and_can_be_retried() {
    let (request, details) = computer("Run command", NO_FIELDS, ExternalReviewReason::MissingDetails);
    let mut state = sessions();
    send(&mut state, SESSION, request);
    let read = read_one(&mut state);
    loaded(&mut state, &read, Err(Failure::Offline));
    let text = fl!("external-approval-load-failed");
    assert!(!text.contains("http") && !text.contains(SESSION) && !text.contains('$'));
    assert_eq!(only_card(&state, SESSION).body, Body::Failed(text));
    let again = read_one_after_retry(&mut state, &read.card).unwrap();
    loaded(&mut state, &again, Ok(details));
    assert!(can_allow(&state));
}

// ------------------------------------------------ the event stream

/// A bridge on the loopback that answers every request with `answer(request)`
/// until it is dropped. A reply without a length ends the connection when
/// `hold` is false, and otherwise keeps it open like a live event stream.
struct Bridge {
    endpoint: BridgeEndpoint,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    serving: tokio::task::JoinHandle<()>,
}

impl Bridge {
    async fn start(token: &str, hold: bool, answer: impl Fn(&str, usize) -> String + Send + Sync + 'static) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = BridgeEndpoint {
            port: listener.local_addr().unwrap().port(),
            token: token.into(),
            protocol_version: ProtocolVersion::CURRENT,
            min_protocol_version: ProtocolVersion::CURRENT,
        };
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = requests.clone();
        let answer = std::sync::Arc::new(answer);
        let serving = tokio::spawn(async move {
            // Dropped with this task, which closes every connection.
            let mut open = tokio::task::JoinSet::new();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (log, answer) = (log.clone(), answer.clone());
                open.spawn(async move {
                    let mut request = Vec::new();
                    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                        assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
                    }
                    let request = String::from_utf8(request).unwrap();
                    let line = request.lines().next().unwrap().to_string();
                    let earlier = log.lock().unwrap().iter().filter(|seen| **seen == line).count();
                    log.lock().unwrap().push(line);
                    let reply = answer(&request, earlier);
                    stream.write_all(reply.as_bytes()).await.unwrap();
                    if hold && !reply.contains("content-length") {
                        std::future::pending::<()>().await;
                    }
                });
            }
        });
        Self { endpoint, requests, serving }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    async fn stop(self) -> Vec<String> {
        self.serving.abort();
        let _ = self.serving.await;
        let requests = self.requests.lock().unwrap().clone();
        requests
    }
}

/// An open event stream that has sent `log`.
fn stream_of(log: &[ExternalEvent]) -> String {
    let events: String =
        log.iter().map(|event| format!("event: external\ndata: {}\n\n", serde_json::to_string(event).unwrap())).collect();
    format!(
        "HTTP/1.1 200 OK\r\nx-yuos-agent-protocol-version: {CURRENT_PROTOCOL_VERSION}\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{events}"
    )
}

fn error_reply(status: &str, code: &str) -> String {
    reply(status, CURRENT_PROTOCOL_VERSION, &json!({"error": "fixture", "code": code}).to_string())
}

async fn next(stream: &mut (impl futures::Stream<Item = StreamUpdate> + Unpin)) -> StreamUpdate {
    tokio::time::timeout(std::time::Duration::from_secs(5), stream.next()).await.expect("an update").unwrap()
}

/// No update for several tries to open the stream.
async fn assert_quiet(stream: &mut (impl futures::Stream<Item = StreamUpdate> + Unpin)) {
    let update = tokio::time::timeout(std::time::Duration::from_millis(400), stream.next()).await;
    assert!(update.is_err(), "unexpected {update:?}");
}

/// Take updates as the App does until the first card can be allowed.
async fn until_reviewed(
    stream: &mut (impl futures::Stream<Item = StreamUpdate> + Unpin),
    connection: &mut BridgeState,
    state: &mut SessionState,
) {
    while cards(state, SESSION).is_empty() {
        let update = next(stream).await;
        assert_eq!(receive(connection, state, update), Received::Changed);
    }
    read_all(connection, state).await;
    assert!(can_allow(state));
}

async fn read_all(connection: &mut BridgeState, state: &mut SessionState) -> bool {
    let mut lost = false;
    for read in external(state).approvals_to_read() {
        let used = connection.endpoint().unwrap().clone();
        let message = load(used.clone(), read).await;
        lost |= lost_bridge(connection, &used, &message);
        external(state).update_approval(message);
    }
    lost
}

/// Runs in a process of its own, whose private runtime directory holds the
/// discovery file and whose empty PATH keeps `systemctl` out of reach.
#[tokio::test]
async fn permission_a_bridge_that_restarts_while_the_user_reads_is_found_through_the_stream() {
    const NAME: &str = "views::tests::permission::permission_a_bridge_that_restarts_while_the_user_reads_is_found_through_the_stream";
    const CHILD: &str = "YUOS_TEST_RESTARTED_BRIDGE";
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os(CHILD).is_none() {
        let runtime = std::env::temp_dir().join(format!("yuos-agent-ui-test-{}", std::process::id()));
        let dir = runtime.join("yuos-agent-bridge");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env(CHILD, "1")
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("PATH", "")
            .output()
            .unwrap();
        std::fs::remove_dir_all(&runtime).unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    let body = BODY.replace("git status", &"x".repeat(40 * 1024));
    let (long, details) = computer("Run command", &body, ExternalReviewReason::TooLong);
    for (request, details) in [(phone(REQUEST), phone_details()), (long, details)] {
        let log = [ExternalEvent::PermissionRequest(request)];
        let old = Bridge::start("old-token-0123456789abcdef-0123456789", true, move |request, _| {
            if request.contains("/events ") {
                stream_of(&log)
            } else {
                reply("200 OK", CURRENT_PROTOCOL_VERSION, &serde_json::to_string(&details).unwrap())
            }
        })
        .await;
        let old_endpoint = old.endpoint.clone();
        let mut connection = BridgeState::connecting();
        connection.connected(old_endpoint.clone());
        let mut state = sessions();
        let mut stream = std::pin::pin!(events(old_endpoint.clone(), SESSION.into()));
        until_reviewed(&mut stream, &mut connection, &mut state).await;
        settle(&mut state);
        let before = press(&state, 0, Some("once"));

        // The bridge restarts with another port and token; nothing else is in flight.
        let old_requests = old.stop().await;
        let new = Bridge::start("new-token-0123456789abcdef-0123456789", true, |request, _| {
            if request.contains("/events ") {
                stream_of(&[ExternalEvent::Status { running: false, ready: true }])
            } else if request.contains("/api/health ") {
                reply("200 OK", CURRENT_PROTOCOL_VERSION, "{}")
            } else {
                error_reply("404 Not Found", "approval_not_pending")
            }
        })
        .await;
        let file = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("yuos-agent-bridge/endpoint.json");
        std::fs::write(&file, serde_json::to_vec(&new.endpoint).unwrap()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();

        let ended = next(&mut stream).await;
        assert!(matches!(ended.change, StreamChange::Interrupted { offline: false }));
        assert_eq!(receive(&mut connection, &mut state, ended), Received::Nothing);
        assert!(!can_allow(&state), "the card may be out of date");
        assert_eq!(external(&mut state).decide(&before), None);
        let offline = next(&mut stream).await;
        assert!(matches!(offline.change, StreamChange::Interrupted { offline: true }));
        assert_eq!(receive(&mut connection, &mut state, offline.clone()), Received::BridgeLost);
        assert_eq!(receive(&mut connection, &mut state, offline.clone()), Received::Nothing, "already looking");
        assert_quiet(&mut stream).await;

        // What the App runs for `BridgeLost`, then its subscription for the endpoint found.
        connection.connected(crate::bridge::ensure_bridge_endpoint().await.unwrap());
        assert_eq!(connection.endpoint(), Some(&new.endpoint));
        assert!(!read_all(&mut connection, &mut state).await);
        assert!(cards(&state, SESSION).is_empty(), "the new bridge has no such request");
        // Late news from the old endpoint changes nothing.
        let late = StreamUpdate { change: StreamChange::Event(ExternalEvent::PermissionRequest(phone("late"))), ..offline.clone() };
        for update in [offline, late] {
            assert_eq!(receive(&mut connection, &mut state, update), Received::Nothing);
        }
        assert!(cards(&state, SESSION).is_empty() && !connection.is_connecting());
        assert_eq!(connection.endpoint(), Some(&new.endpoint));

        let mut stream = std::pin::pin!(events(connection.endpoint().unwrap().clone(), SESSION.into()));
        for _ in 0..2 {
            let update = next(&mut stream).await;
            assert_eq!(receive(&mut connection, &mut state, update), Received::Changed);
        }
        assert!(external(&mut state).ready && cards(&state, SESSION).is_empty());
        let requests = [old_requests, new.stop().await].concat();
        assert!(requests.iter().all(|request| request.starts_with("GET ")), "nothing was submitted: {requests:?}");
    }
}

#[tokio::test]
async fn permission_a_replayed_log_alone_removes_a_card_that_is_over() {
    // The first stream breaks; the next one no longer has the request.
    let served = Bridge::start("fixture-token", false, |request, earlier| match (request.contains("/events "), earlier) {
        (true, 0) => stream_of(&[ExternalEvent::PermissionRequest(phone(REQUEST))]),
        (true, _) => stream_of(&[]),
        _ => error_reply("503 Service Unavailable", "service_unavailable"),
    })
    .await;
    let mut connection = BridgeState::connecting();
    connection.connected(served.endpoint.clone());
    let mut state = sessions();
    let mut stream = std::pin::pin!(events(served.endpoint.clone(), SESSION.into()));
    until_reviewed(&mut stream, &mut connection, &mut state).await;
    let ended = next(&mut stream).await;
    assert_eq!(receive(&mut connection, &mut state, ended), Received::Nothing);
    assert!(!read_all(&mut connection, &mut state).await, "the bridge answered");
    assert_eq!(answers(only_card(&state, SESSION)), [decline()]);
    let replayed = next(&mut stream).await;
    assert_eq!(receive(&mut connection, &mut state, replayed), Received::Changed);
    assert!(cards(&state, SESSION).is_empty() && !connection.is_connecting());
}

#[tokio::test]
async fn permission_an_ended_stream_or_missing_session_is_no_lost_bridge() {
    for (status, code) in [("404 Not Found", "not_found"), ("500 Internal Server Error", "internal")] {
        let served = Bridge::start("fixture-token", false, move |request, earlier| match (request.contains("/events "), earlier) {
            (true, 0) => stream_of(&[ExternalEvent::PermissionRequest(phone(REQUEST))]),
            (true, _) => error_reply(status, code),
            _ => error_reply("404 Not Found", "approval_not_pending"),
        })
        .await;
        let mut connection = BridgeState::connecting();
        connection.connected(served.endpoint.clone());
        let mut state = sessions();
        send(&mut state, OTHER, phone(REQUEST));
        let mut stream = std::pin::pin!(events(served.endpoint.clone(), SESSION.into()));
        until_reviewed(&mut stream, &mut connection, &mut state).await;
        // The end of the stream, then the refusal to open another: each reported once.
        for _ in 0..2 {
            let update = next(&mut stream).await;
            assert!(matches!(update.change, StreamChange::Interrupted { offline: false }));
            assert_eq!(receive(&mut connection, &mut state, update), Received::Nothing);
            assert!(!can_allow_any(&state));
            assert!(!read_all(&mut connection, &mut state).await);
            assert!(cards(&state, SESSION).is_empty());
        }
        assert_quiet(&mut stream).await;
        assert!(served.requests().len() > 4, "still trying");
        assert!(!connection.is_connecting());
        assert_eq!(connection.endpoint(), Some(&served.endpoint));
        assert_eq!(answers(only_card(&state, OTHER)).len(), 2, "another session keeps its card");
    }
}

fn can_allow_any(state: &SessionState) -> bool {
    cards(state, SESSION).iter().any(|card| answers(card).iter().any(|(_, id)| id.is_some()))
}
