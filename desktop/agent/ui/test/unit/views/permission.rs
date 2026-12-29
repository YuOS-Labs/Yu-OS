use super::{App, Message, fl};
use crate::{external::PendingPermission, session::SessionState};
use serde_json::json;
use yuos_agent_protocol::{
    ExternalEvent, ExternalPermissionOption, ExternalPermissionRequest, ExternalReview,
    ExternalReviewReason, external_operation_sha256,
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
            Message::ExternalPermission(id, option) => {
                assert_eq!(id, card.request_id);
                (label, option)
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
#[ignore = "F-3 offer Allow once after reviewing the complete phone operation"]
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
#[ignore = "F-3 offer Allow once at the inclusive phone review limits"]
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
#[ignore = "F-3 restore Allow once for the verified replacement operation"]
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
