use super::*;

#[test]
fn provider_label_prefers_bridge_label() {
    let models = ModelsResponse {
        ready: true,
        provider: "anthropic".into(),
        model: "claude".into(),
        label: "Claude".into(),
        models: Vec::new(),
    };
    assert_eq!(App::provider_model_label(&models), "Claude");
}

#[test]
fn tool_metrics_use_compact_human_readable_units() {
    assert_eq!(format_latency(42), "42 ms");
    assert_eq!(format_latency(1_250), "1.2 s");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1_536), "1.5 KiB");
    assert_eq!(format_bytes(2 * 1_024 * 1_024), "2.0 MiB");
}

#[test]
fn a_permission_without_a_refusal_option_can_still_be_declined_alone() {
    let mut sessions = crate::session::SessionState::default();
    let session = serde_json::json!({
        "id":"s", "agent":"fixture", "agent_name":"Fixture", "title":"Test", "cwd":"/fixture",
        "created_ms":1, "updated_ms":1
    });
    let index = sessions.merge_external(vec![serde_json::from_value(session).unwrap()], Some("s")).unwrap();
    let mut send = |event: serde_json::Value| sessions.apply_external("s", serde_json::from_value(event).unwrap());
    let request = |id: &str, options: serde_json::Value| serde_json::json!({
        "type":"permission_request", "request_id":id, "title":"Run command", "options":options,
        "review":"phone", "review_reason":[], "operation_json":"{}", "operation_sha256":"0"
    });
    let allow = serde_json::json!({"id":"once","name":"Allow once","kind":"allow_once"});
    let reject = serde_json::json!({"id":"no","name":"No","kind":"reject_once"});
    send(request("a", serde_json::json!([allow])));
    send(request("b", serde_json::json!([allow, reject])));

    let cards = |sessions: &crate::session::SessionState| -> Vec<Vec<(String, String, Option<String>)>> {
        let state = sessions.iter().nth(index).unwrap().external.as_ref().unwrap();
        state.permissions.iter().map(|permission| {
            App::permission_answers(permission).into_iter().map(|(label, _, message)| match message {
                Message::ExternalPermission(answer) => (label, answer.card.request_id, answer.option_id),
                _ => panic!("a permission button must answer its request"),
            }).collect()
        }).collect()
    };
    let shown = cards(&sessions);
    assert_eq!(shown[0], [(fl!("external-decline"), "a".to_string(), None)]);
    assert_eq!(shown[1], [("No".to_string(), "b".to_string(), Some("no".to_string()))]);
    assert_eq!(
        crate::external::permission_decision("a", None, None),
        serde_json::json!({"request_id":"a", "option_id":null})
    );

    let resolved = serde_json::json!({"type":"permission_resolved","request_id":"a"});
    sessions.apply_external("s", serde_json::from_value(resolved).unwrap());
    assert_eq!(cards(&sessions), shown[1..]);
}

mod permission {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/views/permission.rs"));
}
