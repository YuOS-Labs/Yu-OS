use super::*;

fn review() -> SystemReview {
    serde_json::from_value(json!({
        "schema_version":1, "id":"approval-1", "revision":3, "kind":"capability",
        "status":"pending", "status_message":null,
        "subject":{"app_id":null,"name":"Yu OS Agent","version":null,"publisher":null},
        "initiator":"Yu OS Agent", "context":[{"label":"Requester-supplied reason","value":"Read the requested report"}],
        "permissions":[{
            "id":"approval-1","verb":"fs.read","label":"Read files","blurb":"Read the specified files.",
            "risk":"medium","scope":{"kind":"fixed","description":"/tmp/report.txt"},
            "condition":null,"uses":[],"current":null,
            "supported_choices":["deny","allow_once"],"unsupported_reason":null
        }],
        "disclosures":[],"changes":null,"contract_digest":null,"actions":["cancel","apply_choices"]
    })).unwrap()
}

#[test]
fn web_reviews_use_os_labels_and_the_displayed_revision() {
    let view = project(review()).unwrap();
    assert_eq!(view.label, "Read files");
    assert_eq!(view.target, "/tmp/report.txt");
    assert_eq!(view.revision, "3");
    let decision = decision_for(
        &review(),
        DecisionBody {
            revision: "3".into(),
            choice: PermissionChoice::AllowOnce,
        },
    )
    .unwrap();
    assert_eq!(decision.action, ReviewAction::ApplyChoices);
    assert_eq!(decision.choices[0].permission_id, "approval-1");
    assert_eq!(
        decision_for(
            &review(),
            DecisionBody {
                revision: "2".into(),
                choice: PermissionChoice::AllowOnce,
            }
        )
        .unwrap_err()
        .0,
        StatusCode::CONFLICT
    );
}

#[test]
fn denial_grants_nothing_and_unsupported_or_forged_choices_are_rejected() {
    let denied = decision_for(
        &review(),
        DecisionBody {
            revision: "3".into(),
            choice: PermissionChoice::Deny,
        },
    )
    .unwrap();
    assert_eq!(denied.action, ReviewAction::Cancel);
    assert!(denied.choices.is_empty());
    assert!(decision_for(
        &review(),
        DecisionBody {
            revision: "3".into(),
            choice: PermissionChoice::AllowForever,
        }
    )
    .is_err());
    assert!(serde_json::from_value::<DecisionBody>(json!({
        "revision":"3", "choice":"allow_once", "owner_uid":0
    }))
    .is_err());
}

const F3_VIEW_TASK: &str = "task-f3-37";
const F3_VIEW_SESSION: &str = "task-f3-91";
const F3_VIEW_REASON: &str = "  Inspect the report\n核对清单 🗂️\t第二行  ";

// Exercise the broker's real show/get path in process. Both approvals have
// the same task-looking session, but only one has an execution binding.
fn f3_view_reviews() -> (SystemReview, SystemReview, SystemReview) {
    let (english, chinese, standalone, _) = f3_view_reviews_and_list();
    (english, chinese, standalone)
}

// Also returns the broker's pending list, read in English.
fn f3_view_reviews_and_list() -> (SystemReview, SystemReview, SystemReview, PendingReviews) {
    use crate::approvals::{self, LocalApprovalInvocation};
    use crate::caps::{ConsentContext, Scope, Verb};
    use crate::i18n::{current_locale, set_locale, Locale};
    use crate::test_env::{lock_env, TestEnvVarGuard};
    use crate::yuosd::{client_identity::ClientIdentity, system_review};

    struct RestoreLocale(Locale);
    impl Drop for RestoreLocale {
        fn drop(&mut self) {
            set_locale(self.0);
        }
    }

    let _lock = lock_env();
    let root = tempfile::tempdir().unwrap();
    let _data = TestEnvVarGuard::set("YUOS_DATA_DIR", root.path().join("data"));
    let _caps = TestEnvVarGuard::set("YUOS_CAPS_DATA_DIR", root.path().join("caps"));
    let _locale = RestoreLocale(current_locale());
    let client = ClientIdentity {
        uid: Some(42_101),
        ..ClientIdentity::unknown()
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let read = |id: &str| -> SystemReview {
        let value = runtime
            .block_on(system_review::show(json!({"id": id}), &client))
            .unwrap();
        serde_json::from_value(value).unwrap()
    };
    let submit = |context, reason: &str| {
        approvals::submit_owned_with_context(
            Verb::SYS_OBSERVE,
            Scope::Wild,
            F3_VIEW_SESSION,
            reason,
            None,
            client.uid,
            context,
        )
        .unwrap()
    };
    LocalApprovalInvocation::new(F3_VIEW_TASK)
        .unwrap()
        .sync_scope(|| {
            let bound = submit(Some(ConsentContext::Attended), F3_VIEW_REASON);
            let unbound = submit(None, "");
            let request = approvals::lookup_pending(&bound).unwrap();
            let binding = request.execution.unwrap();
            assert_eq!(binding.identity.task_id, F3_VIEW_TASK);
            assert_ne!(binding.identity.task_id, request.session);
            assert!(approvals::lookup_pending(&unbound)
                .unwrap()
                .execution
                .is_none());
            set_locale(Locale::En);
            let english = read(&bound);
            let standalone = read(&unbound);
            let list = runtime
                .block_on(system_review::pending(json!({"limit": 100}), &client))
                .unwrap();
            let list = serde_json::from_value(list).unwrap();
            set_locale(Locale::ZhCn);
            (english, read(&bound), standalone, list)
        })
}

fn f3_view_card(review: &SystemReview) -> Value {
    serde_json::to_value(project(review.clone()).unwrap()).unwrap()
}

fn assert_f3_view_fields(review: &SystemReview, reason: &str) {
    let card = f3_view_card(review);
    let permission = &review.permissions[0];
    assert_eq!(card["id"], review.id);
    assert_eq!(card["revision"], review.revision.to_string());
    assert_eq!(card["status"], json!(review.status));
    assert_eq!(card["verb"], permission.verb);
    assert_eq!(card["label"], permission.label);
    assert_eq!(card["description"], permission.blurb);
    assert_eq!(card["target"], permission.scope.description);
    assert_eq!(card["risk"], json!(permission.risk));
    assert_eq!(card["reason"], reason);
    assert_eq!(card["details"], json!(review.context));
    assert_eq!(card["choices"], json!(permission.supported_choices));
    assert_eq!(card["requires_administrator"], review.requires_administrator);
}

#[test]
fn f3_view_english_and_chinese_cards_use_the_displayed_fields() {
    let (english, chinese, standalone) = f3_view_reviews();
    assert_eq!(english.id, chinese.id);
    assert_eq!(english.revision, chinese.revision);
    assert_ne!(english.permissions[0].label, chinese.permissions[0].label);
    assert_ne!(english.permissions[0].blurb, chinese.permissions[0].blurb);
    assert_ne!(english.permissions[0].scope, chinese.permissions[0].scope);
    assert_ne!(english.context, chinese.context);
    for source in [&english, &chinese] {
        assert_eq!(
            source.permissions[0].supported_choices,
            [PermissionChoice::Deny, PermissionChoice::AllowOnce]
        );
        assert_f3_view_fields(source, F3_VIEW_REASON);
    }
    assert_f3_view_fields(&standalone, "");
}

#[test]
fn f3_view_bound_card_reports_the_task_in_both_languages() {
    let (english, chinese, _) = f3_view_reviews();
    for source in [english, chinese] {
        let card = f3_view_card(&source);
        assert_eq!(card.get("task_id"), Some(&json!(F3_VIEW_TASK)));
    }
}

#[test]
fn f3_view_unbound_card_has_explicit_null_even_with_a_session() {
    let (bound, _, standalone) = f3_view_reviews();
    assert!(standalone
        .context
        .iter()
        .any(|row| row.label == "Session" && row.value == F3_VIEW_SESSION));
    let cards = serde_json::to_value([
        project(bound.clone()).unwrap(),
        project(standalone.clone()).unwrap(),
    ])
    .unwrap();
    assert_ne!(bound.id, standalone.id);
    assert_eq!(cards[0]["id"], bound.id);
    assert_eq!(cards[1]["id"], standalone.id);
    assert_eq!(cards[1].get("task_id"), Some(&Value::Null));
    assert_eq!(cards[0].get("task_id"), Some(&json!(F3_VIEW_TASK)));
}

#[test]
fn f3_view_pending_list_keeps_each_requests_own_task() {
    let (bound, _, standalone, list) = f3_view_reviews_and_list();
    assert_eq!(list.reviews.len(), 2);
    let cards = serde_json::to_value(
        list.reviews
            .into_iter()
            .map(|review| project(review).unwrap())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for (source, task) in [(&bound, json!(F3_VIEW_TASK)), (&standalone, Value::Null)] {
        let card = cards
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["id"] == source.id)
            .unwrap();
        assert_eq!(card.get("task_id"), Some(&task));
        assert_eq!(*card, f3_view_card(source));
    }
}

#[test]
fn f3_view_preserves_large_decimal_revision_and_ordered_duplicate_details() {
    let mut source = review();
    source.context = serde_json::from_value(json!([
        {"label":"位置", "value":"雪\nβ"},
        {"label":"Requester-supplied reason", "value":F3_VIEW_REASON},
        {"label":"位置", "value":"另一个位置"},
        {"label":"位置", "value":"雪\nβ"},
        {"label":"Other", "value":"雪\nβ"}
    ]))
    .unwrap();
    for (revision, decimal) in [
        (9_007_199_254_740_993, "9007199254740993"),
        (u64::MAX, "18446744073709551615"),
    ] {
        source.revision = revision;
        let wire = serde_json::to_vec(&source).unwrap();
        let decoded: SystemReview = serde_json::from_slice(&wire).unwrap();
        assert_eq!(decoded, source);
        assert_f3_view_fields(&decoded, F3_VIEW_REASON);
        assert_eq!(f3_view_card(&decoded)["revision"], decimal);
    }
}

#[test]
fn f3_view_missing_reason_never_uses_an_action_or_another_detail() {
    let mut source = review();
    source.context = serde_json::from_value(json!([
        {"label":"Requested action", "value":"Review this action"},
        {"label":"Session", "value":F3_VIEW_SESSION}
    ]))
    .unwrap();
    assert_f3_view_fields(&source, "");
    source.context.clear();
    assert_f3_view_fields(&source, "");
}

#[test]
fn f3_view_rejects_empty_detail_values_under_the_os_contract() {
    for empty in ["", " \t\n"] {
        let mut source = review();
        source.context[0].value = empty.into();
        assert!(source.validate().is_err());
        assert_eq!(
            project(source).unwrap_err().0,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
