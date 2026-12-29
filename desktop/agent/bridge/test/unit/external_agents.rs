use super::*;

// M6.protocol.md §§3.2–3.7. The first pair is the published byte vector.
// Other digests were computed independently with hashlib over compact UTF-8 JSON.
const SAMPLE: &str = concat!(
    r#"{"tool_call_id":"call_7","kind":"execute","title":"Run command","fields":["#,
    r#"{"name":"input.command","value":"git status"},"#,
    r#"{"name":"input.cwd","value":"/home/me/project"}]}"#,
);
const SAMPLE_SHA: &str = "ef4cd8679a14650a475014096e0abb25e44018ab87626982fdd0599debc7b556";
const PUSH_SHA: &str = "930e2e59f66df3db8feb9675eba6f794c2a30489350321dff76eadfc402afb05";

fn sample_call() -> Value {
    json!({
        "toolCallId": "call_7", "kind": "execute", "title": "Run command",
        "rawInput": {"cwd": "/home/me/project", "command": "git status"}
    })
}

fn operation(card: &Value) -> Value {
    serde_json::from_str(card["operation_json"].as_str().unwrap()).unwrap()
}

// The handlers publish synchronously. Read only queued messages on the current
// thread, without yielding to the delayed permission notification or starting ACP.
struct Session {
    live: Arc<Live>,
    manager: Arc<Manager>,
    conn: Arc<Conn>,
    replies: mpsc::UnboundedReceiver<Value>,
    events: broadcast::Receiver<ExternalEvent>,
}

impl Session {
    fn new(id: &str) -> Self {
        let record: Record = serde_json::from_value(json!({
            "id": id, "agent": "fixture", "provider_session_id": id, "cwd": "/fixture",
            "title": "Test session", "created_ms": 1, "updated_ms": 1
        })).unwrap();
        let changes = Arc::new(watch::Sender::new(0));
        let live = Arc::new(Live::new(record.clone(), changes.clone()));
        let manager = Arc::new(Manager {
            path: PathBuf::new(),
            records: Mutex::new(vec![record]),
            live: Mutex::new(HashMap::from([(id.to_owned(), live.clone())])),
            changes,
        });
        let (writer, replies) = mpsc::unbounded_channel();
        let conn = Arc::new(Conn {
            writer,
            pending: Arc::default(),
            next_id: AtomicU64::new(1),
            closed: watch::channel(false).1,
            child: Mutex::new(None),
        });
        {
            let mut state = live.state.lock().unwrap();
            state.conn = Some(conn.clone());
            state.provider_session_id = Some(id.to_owned());
            state.running = true;
            state.ready = true;
        }
        let (_, events) = live.subscribe();
        Self { live, manager, conn, replies, events }
    }

    fn update(&self, kind: &str, mut call: Value) {
        call["sessionUpdate"] = json!(kind);
        self.live.handle_update(&self.manager, &call);
    }

    fn request(&mut self, call: Value) -> Value {
        self.live.handle_request(
            &self.conn,
            json!(37),
            "session/request_permission",
            &json!({
                "sessionId": self.live.record.id, "toolCall": call,
                "options": [{"optionId": "once", "kind": "allow_once", "name": "Allow once"}]
            }),
        );
        self.next_card()
    }

    fn permission_events(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        loop {
            let event = match self.events.try_recv() {
                Ok(event) => serde_json::to_value(event).unwrap(),
                Err(broadcast::error::TryRecvError::Empty) => return events,
                Err(error) => panic!("lost event: {error}"),
            };
            if matches!(
                event["type"].as_str(),
                Some("permission_request" | "permission_resolved")
            ) {
                events.push(event);
            }
        }
    }

    #[track_caller]
    fn next_card(&mut self) -> Value {
        let mut events = self.permission_events();
        assert_eq!(events.len(), 1, "expected exactly one permission event");
        let card = events.pop().unwrap();
        assert_eq!(card["type"], "permission_request");
        assert!(card["request_id"].as_str().is_some_and(|id| !id.is_empty()));
        assert_eq!(card["options"], json!([{"id":"once","name":"Allow once","kind":"allow_once"}]));
        assert!(matches!(self.replies.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
        let (log, _) = self.live.subscribe();
        let latest = log.iter().rev().find(|e| matches!(e, ExternalEvent::PermissionRequest { .. }));
        assert_eq!(serde_json::to_value(latest).unwrap(), card, "replay the latest card");
        card
    }

    fn pending(&self) -> Value {
        let status = serde_json::to_value(self.live.status()).unwrap();
        let pending = status["pending_permissions"].as_array().unwrap();
        assert_eq!(pending.len(), 1, "one pending permission per request");
        pending[0].clone()
    }

    #[track_caller]
    fn check(&self, card: &Value, title: &str, review: &str, reasons: &[&str], sha: &str) {
        let pending = self.pending();
        for view in [card, &pending] {
            assert_eq!(view["review"], review);
            assert_eq!(view["review_reason"], json!(reasons));
            assert_eq!(view["operation_sha256"], sha);
            if review == "phone" {
                assert!(view["operation_json"].is_string());
            } else {
                assert!(view.get("operation_json").is_some_and(Value::is_null));
                assert_eq!(view.as_object().unwrap().len(), 8, "no extra full-text fields");
            }
            let shown = view["title"].as_str().unwrap();
            if title.len() <= 1024 {
                assert_eq!(shown, title);
            } else {
                assert!(shown.len() <= 1024 && !shown.is_empty());
                assert!(!title.starts_with(shown), "mark the shortened title");
            }
        }
        assert_eq!(&pending, card, "status and the event must show the same card");
    }

    #[track_caller]
    fn check_sample(&self, card: &Value) {
        assert_eq!(card["operation_json"], SAMPLE);
        self.check(card, "Run command", "phone", &[], SAMPLE_SHA);
    }
}

#[tokio::test]
async fn status_only_and_unrelated_updates_leave_the_pending_request_unchanged() {
    let mut session = Session::new("one");
    session.update("tool_call", sample_call());
    let card = session.request(sample_call());
    let before = session.pending();
    assert_eq!(card["title"], "Run command");
    for key in ["request_id", "title", "options"] {
        assert_eq!(before[key], card[key]);
    }
    session.update("tool_call_update", json!({"toolCallId":"call_7","status":"in_progress"}));
    session.update("tool_call_update", sample_call());
    session.update("tool_call", json!({"toolCallId":"call_8","title":"Other","rawInput":"other"}));
    session.update("tool_call_update", json!({"toolCallId":"call_8","rawInput":"changed"}));
    assert!(session.permission_events().is_empty());
    assert!(session.replies.is_empty());
    assert_eq!(session.pending(), before);
    assert!(session.live.is_waiting());
}

#[tokio::test]
async fn cancellation_removes_the_pending_card_and_replies_to_the_original_rpc_once() {
    let mut session = Session::new("one");
    let card = session.request(json!({}));
    assert_eq!(card["title"], "Permission requested");
    assert_eq!(session.pending()["request_id"], card["request_id"]);
    session.live.cancel();
    assert_eq!(session.permission_events(), vec![json!({
        "type":"permission_resolved", "request_id":card["request_id"]
    })]);
    assert_eq!(session.replies.try_recv().unwrap(), json!({
        "jsonrpc":"2.0", "id":37, "result":{"outcome":{"outcome":"cancelled"}}
    }));
    assert_eq!(session.replies.try_recv().unwrap()["method"], "session/cancel");
    assert!(session.replies.is_empty());
    assert!(!session.live.is_waiting());
    assert!(session.live.status().pending_permissions.is_empty());
}

#[tokio::test]
async fn published_operation_matches_the_frozen_vector() {
    let mut session = Session::new("one");
    let card = session.request(sample_call());
    session.check_sample(&card);
}

#[tokio::test]
async fn operation_fields_preserve_order_and_convert_non_strings_to_compact_json() {
    let mut session = Session::new("one");
    let card = session.request(json!({
        "toolCallId":"c", "kind":"edit",
        "rawInput":{
            "é":{"n":1}, "z":9007199254740993_u64, "flag":true,
            "b":null, "a":[1,false], "A":"\"quoted\"\\\n"
        },
        "locations":[{"path":"/z","line":7},{"path":"/a"}],
        "content":[
            {"type":"content","content":{"type":"text","text":"before\n"}},
            {"type":"diff","path":"/file","oldText":"old","newText":"new"},
            {"type":"content","content":{"type":"text","text":"after"}}
        ]
    }));
    session.check(&card, "edit", "phone", &[],
        "25ff10496bddb9bb6541df6dfe6161d8ae048945c83932941d893fbd4ebb18ab");
    assert_eq!(operation(&card), json!({
        "tool_call_id":"c", "kind":"edit", "title":"edit",
        "fields":[
            {"name":"input.A","value":"\"quoted\"\\\n"},
            {"name":"input.a","value":"[1,false]"},
            {"name":"input.b","value":"null"},
            {"name":"input.flag","value":"true"},
            {"name":"input.z","value":"9007199254740993"},
            {"name":"input.é","value":"{\"n\":1}"},
            {"name":"location","value":"/z:7"},
            {"name":"location","value":"/a"},
            {"name":"content","value":"before\n"},
            {"name":"diff.path","value":"/file"},
            {"name":"diff.old","value":"old"},
            {"name":"diff.new","value":"new"},
            {"name":"content","value":"after"}
        ]
    }));
}

#[tokio::test]
async fn array_input_uses_one_field_and_the_default_title() {
    let mut session = Session::new("one");
    let card = session.request(json!({"toolCallId":"x","rawInput":[7,true,"é"]}));
    session.check(&card, "Permission requested", "phone", &[],
        "2c3bfa45b38064891d18f72164a3923e78969e462b0018b7b6c73942c9830392");
    assert_eq!(card["operation_json"], concat!(
        r#"{"tool_call_id":"x","kind":"","title":"Permission requested","fields":["#,
        r#"{"name":"input","value":"[7,true,\"é\"]"}]}"#
    ));
}

#[tokio::test]
async fn interleaved_calls_are_looked_up_by_id() {
    let mut session = Session::new("one");
    session.update("tool_call", sample_call());
    session.update("tool_call", json!({
        "toolCallId":"call_8","title":"Other","kind":"read","rawInput":{"command":"other"}
    }));
    let card = session.request(json!({"toolCallId":"call_7"}));
    session.check_sample(&card);
}

#[tokio::test]
async fn incremental_input_survives_later_updates_and_an_explicit_title_wins() {
    let mut session = Session::new("one");
    session.update("tool_call", json!({
        "toolCallId":"call_7","kind":"execute","title":"Old","rawInput":{"command":"old"}
    }));
    session.update("tool_call_update", json!({
        "toolCallId":"call_7","rawInput":sample_call()["rawInput"]
    }));
    session.update("tool_call_update", json!({"toolCallId":"call_7","status":"pending"}));
    session.update("tool_call_update", json!({"toolCallId":"call_8","rawInput":"unrelated"}));
    let card = session.request(json!({"toolCallId":"call_7","title":"Run command"}));
    session.check_sample(&card);
}

#[tokio::test]
async fn supplied_input_overrides_the_cached_operation() {
    let mut session = Session::new("one");
    session.update("tool_call", sample_call());
    let card = session.request(json!({
        "toolCallId":"call_7","rawInput":{"command":"git push","cwd":"/home/me/project"}
    }));
    session.check(&card, "Run command", "phone", &[], PUSH_SHA);
    assert_eq!(card["operation_json"], SAMPLE.replace("git status", "git push"));
}

#[tokio::test]
async fn late_call_details_replace_the_same_card() {
    let mut session = Session::new("one");
    let first = session.request(json!({"toolCallId":"call_7"}));
    session.update("tool_call", sample_call());
    let updated = session.next_card();
    assert_eq!(updated["request_id"], first["request_id"]);
    session.check_sample(&updated);
}

#[tokio::test]
async fn material_updates_refresh_the_operation_digest_and_review_in_place() {
    let mut session = Session::new("one");
    let first = session.request(sample_call());
    for (mut delta, title, pointer, value, sha) in [
        (json!({"rawInput":{"command":"git push","cwd":"/home/me/project"}}),
         "Run command", "/fields/0/value", "git push", PUSH_SHA),
        (json!({"title":"Push"}), "Push", "/title", "Push",
         "2c80c80c55f2b26cc29fd672b55118b6b232031e1355dc44d3cd610310ba674c"),
        (json!({"kind":"other"}), "Push", "/kind", "other",
         "77b262cef28ba9f42b5146e8daa3a26d743f196c3d48544f32f0261b5f430880"),
        (json!({"locations":[{"path":"/repo","line":7}]}), "Push", "/fields/2/value", "/repo:7",
         "6559151d251d02725c3399910c5361e3ee93e86a44c8f809887d2c397975ee37"),
        (json!({"content":[{"type":"content","content":{"type":"text","text":"check"}}]}),
         "Push", "/fields/3/value", "check",
         "397ca5362b50957d9e3b982b568c7065e984ce59c79b861d04ba7e91c6bf0ae4"),
    ] {
        delta["toolCallId"] = json!("call_7");
        session.update("tool_call_update", delta);
        let updated = session.next_card();
        assert_eq!(updated["request_id"], first["request_id"]);
        session.check(&updated, title, "phone", &[], sha);
        let op = operation(&updated);
        assert_eq!(op.pointer(pointer).unwrap(), value);
        assert_eq!(op["fields"][0]["value"], "git push");
    }
    session.update("tool_call_update", json!({
        "toolCallId":"call_7","content":[{"type":"future"}]
    }));
    let hidden = session.next_card();
    assert_eq!(hidden["request_id"], first["request_id"]);
    session.check(&hidden, "Push", "computer", &["unknown_content"],
        "b42be185d6eca2b3dc610755f6c298bd910a771c4419a75db24a06e6d6eb0d49");
}

#[tokio::test]
async fn missing_tool_call_keeps_the_input_in_the_digest() {
    let mut session = Session::new("one");
    session.update("tool_call", sample_call());
    let card = session.request(json!({"kind":"execute","rawInput":"ls"}));
    session.check(&card, "execute", "computer", &["missing_tool_call"],
        "d3999279428e627a767ffb4f81a45579771e9836b4cc28847983f0ef343f05db");
}

#[tokio::test]
async fn unknown_id_in_this_session_has_no_details() {
    let other = Session::new("other");
    other.update("tool_call", sample_call());
    let mut session = Session::new("one");
    session.update("tool_call", json!({"toolCallId":"call_8","rawInput":"other"}));
    let card = session.request(json!({"toolCallId":"call_7"}));
    session.check(&card, "Permission requested", "computer", &["missing_details"],
        "2863ac2397d3377331133aa42a8815e9bbe234fca5a5286e7b5f3bbf26b931d1");
}

#[tokio::test]
async fn unrecognized_content_prevents_phone_review_even_with_known_input() {
    let mut session = Session::new("one");
    let card = session.request(json!({
        "toolCallId":"x", "kind":"k", "title":"T", "rawInput":"v",
        "content":[{"type":"future","z":42}]
    }));
    session.check(&card, "T", "computer", &["unknown_content"],
        "0d9f901bd964a53f01aca3469874762061e9e553a5fc6e262df2d8d24db2090c");
}

#[tokio::test]
async fn long_command_is_computer_only() {
    let mut call = sample_call();
    call["rawInput"]["command"] = json!("x".repeat(40 * 1024));
    let mut session = Session::new("one");
    let card = session.request(call);
    session.check(&card, "Run command", "computer", &["too_long"],
        "49131d92f8a39421c7cab35c2a576f33f2ccef7f63072e83237055a7acd0b887");
}

#[track_caller]
fn check_operation_size(bytes: usize, review: &str, sha: &str) {
    // Include both a multibyte character and an escape in the serialized size.
    let fixed = SAMPLE.len() - "git status".len() + "é\\n".len();
    let padding = "x".repeat(bytes - fixed);
    let mut call = sample_call();
    call["rawInput"]["command"] = json!(format!("é\n{padding}"));
    let mut session = Session::new("one");
    let card = session.request(call);
    if review == "phone" {
        session.check(&card, "Run command", "phone", &[], sha);
        let expected = SAMPLE.replace("git status", &format!("é\\n{padding}"));
        assert_eq!(expected.len(), bytes);
        assert!(card["operation_json"] == expected);
    } else {
        session.check(&card, "Run command", review, &["too_long"], sha);
    }
}

#[tokio::test]
async fn phone_operation_byte_limit() {
    check_operation_size(32 * 1024, "phone",
        "bedb2d7a6038cfea760c658808923a037528bf8c6a5fa53c36760696744d097d");
    check_operation_size(32 * 1024 + 1, "computer",
        "9bf3c332bc727589fc3e888e577117df4152223f93c78ef88229cbe9a4ec4bda");
}

#[tokio::test]
async fn computer_operation_byte_limit() {
    check_operation_size(1024 * 1024, "computer",
        "26437a74a52882cda7f6928e54c4d86e6006e863edaa089121241dbc96c31a24");
}

#[tokio::test]
async fn one_byte_over_the_computer_limit_allows_no_review() {
    check_operation_size(1024 * 1024 + 1, "none",
        "ac70455b75d18626e51cff20d8fa7696f1e9099e7a63f913100cd609cd62d424");
}

#[tokio::test]
async fn phone_string_limits_are_inclusive() {
    for (field, limit, exact, over) in [
        ("toolCallId", 256,
         "ca77edcb98cb4acf1b9695487e28a9826d89b952c60a7652588189d548ceb531",
         "182938554be3bf9e0dff13bcc3a04ab1c4f528271d582021421926a841a16a28"),
        ("kind", 64,
         "cadf81f19106211790b13802fb08a6ce3b0e806c8e4cdd50decfa437b35b9a1f",
         "950c079a09fe1a61dcd1d4516396ee90e08a6f3684ec085c4a6715f7e4bbb98f"),
        ("title", 1024,
         "09c3e4e47256a2f9914d1da8def700f8fb593619a7795e10f3e3b3012c67a396",
         "377a308e0a71d54b63e92bde22500371bc70e5d67fa5f4264683e6c6bc9bf735"),
    ] {
        let at_limit = "é".repeat(limit / 2);
        for (text, review, sha) in [
            (at_limit.clone(), "phone", exact),
            (format!("x{at_limit}"), "computer", over),
        ] {
            let mut call = json!({"toolCallId":"x","kind":"k","title":"T","rawInput":"v"});
            call[field] = json!(text);
            let title = call["title"].as_str().unwrap().to_owned();
            let mut session = Session::new("one");
            let card = session.request(call);
            let reasons: &[&str] = if review == "phone" { &[] } else { &["too_long"] };
            session.check(&card, &title, review, reasons, sha);
            if review == "phone" {
                let key = if field == "toolCallId" { "tool_call_id" } else { field };
                assert_eq!(operation(&card)[key], text);
            }
        }
    }
}

#[tokio::test]
async fn repeated_locations_each_count_as_one_field() {
    for (count, review, sha) in [
        (256, "phone", "f7170cba6b499b1e0f6ae2c856c972b4fc64b42420f18766e12eab5f01d5b452"),
        (257, "computer", "efafd9461311af16915bb4ece0f034261cdf476d483be939a4d70266fbd701f2"),
    ] {
        let mut session = Session::new("one");
        let card = session.request(json!({
            "toolCallId":"x", "kind":"k", "title":"T", "locations":vec![json!({"path":"p"}); count]
        }));
        let reasons: &[&str] = if review == "phone" { &[] } else { &["too_long"] };
        session.check(&card, "T", review, reasons, sha);
        if review == "phone" {
            assert_eq!(operation(&card)["fields"].as_array().unwrap().len(), count);
        }
    }
}

#[tokio::test]
async fn status_after_an_explicit_input_does_not_restore_the_cached_command() {
    let mut session = Session::new("one");
    session.update("tool_call", sample_call());
    let card = session.request(json!({
        "toolCallId":"call_7","rawInput":{"command":"git push","cwd":"/home/me/project"}
    }));
    session.update("tool_call_update", json!({
        "toolCallId":"call_7","status":"in_progress","title":null,"rawInput":null,"content":null
    }));
    assert!(session.permission_events().is_empty());
    session.check(&card, "Run command", "phone", &[], PUSH_SHA);
}

#[test]
fn input_keys_sort_by_utf8_bytes() {
    // UTF-16 order would put U+1F600 before U+FF5E.
    let operation = describe(&json!({
        "toolCallId":"x", "rawInput":{"\u{1F600}":"4","\u{FF5E}":"3","b":"2","B":"1"}
    }));
    let fields = serde_json::from_str::<Value>(operation.json.as_deref().unwrap()).unwrap();
    let values: Vec<_> = fields["fields"].as_array().unwrap().iter().map(|f| f["value"].clone()).collect();
    assert_eq!(values, ["1", "2", "3", "4"]);
}

#[tokio::test]
async fn empty_input_has_no_fields_and_reasons_keep_the_protocol_order() {
    let mut session = Session::new("one");
    let card = session.request(json!({"toolCallId":"x","rawInput":{}}));
    assert_eq!(card["review"], "computer");
    assert_eq!(card["review_reason"], json!(["missing_details"]));

    let card = Session::new("two").request(json!({"rawInput":{},"title":"t".repeat(1025)}));
    assert_eq!(card["review_reason"], json!(["missing_tool_call", "missing_details", "too_long"]));

    let card = Session::new("three").request(json!({
        "title":"t".repeat(1025), "content":[{"type":"future"},{"type":"future"}]
    }));
    assert_eq!(card["review_reason"], json!(["missing_tool_call", "unknown_content", "too_long"]));
}

#[tokio::test]
async fn new_file_diffs_show_null_as_the_old_text() {
    for diff in [
        json!({"type":"diff","path":"/new","newText":"hi"}),
        json!({"type":"diff","path":"/new","oldText":null,"newText":"hi"}),
    ] {
        let card = Session::new("one").request(json!({"toolCallId":"x","content":[diff]}));
        assert_eq!(card["review"], "phone");
        assert_eq!(operation(&card)["fields"], json!([
            {"name":"diff.path","value":"/new"},
            {"name":"diff.old","value":"null"},
            {"name":"diff.new","value":"hi"}
        ]));
    }
}

#[tokio::test]
async fn content_the_phone_cannot_show_is_kept_for_the_computer() {
    for item in [
        json!({"type":"content","content":{"type":"image","mimeType":"image/png","data":"AA=="}}),
        json!({"type":"content","content":{"type":"resource_link","uri":"file:///a","name":"a"}}),
        json!({"type":"content","content":{"type":"resource","resource":{"uri":"file:///a","text":"a"}}}),
        json!({"type":"terminal","terminalId":"t"}),
        json!({"type":"diff","path":"/a","oldText":7,"newText":"b"}),
    ] {
        let mut session = Session::new("one");
        let card = session.request(json!({"toolCallId":"x","rawInput":"v","content":[item]}));
        assert_eq!(card["review"], "computer");
        assert_eq!(card["review_reason"], json!(["unknown_content"]));
        let id = card["request_id"].as_str().unwrap();
        let details = serde_json::to_value(session.live.permission_details(id).unwrap()).unwrap();
        assert_eq!(operation(&details)["fields"], json!([
            {"name":"input","value":"v"}, {"name":"content.other","value":item.to_string()}
        ]));
    }
}

#[tokio::test]
async fn long_operations_stay_out_of_every_event() {
    let mut session = Session::new("one");
    let mut call = sample_call();
    call["rawInput"]["command"] = json!("x".repeat(1024 * 1024));
    call["title"] = json!("y".repeat(4096));
    let card = session.request(call);
    assert_eq!(card["review"], "none");
    let (log, _) = session.live.subscribe();
    assert!(log.iter().any(|event| matches!(event, ExternalEvent::ToolCall { .. })));
    assert!(serde_json::to_string(&log).unwrap().len() < 8192);
}

#[tokio::test]
async fn replay_keeps_one_card_per_request() {
    let mut session = Session::new("one");
    session.request(sample_call());
    session.update("tool_call_update", json!({"toolCallId":"call_7","title":"Push"}));
    session.next_card();
    let (log, _) = session.live.subscribe();
    let cards = log.iter().filter(|event| matches!(event, ExternalEvent::PermissionRequest(_)));
    assert_eq!(cards.count(), 1);
}

#[tokio::test]
async fn answered_and_cancelled_requests_never_come_back() {
    let mut session = Session::new("one");
    let card = session.request(sample_call());
    let refuse = |card: &Value| ExternalPermissionDecision {
        request_id: card["request_id"].as_str().unwrap().into(),
        option_id: None,
        operation_sha256: None,
    };
    session.live.decide_permission(refuse(&card)).unwrap();
    assert_eq!(session.permission_events().len(), 1);
    assert_eq!(session.replies.try_recv().unwrap()["result"]["outcome"], json!({"outcome":"cancelled"}));
    session.update("tool_call_update", json!({"toolCallId":"call_7","title":"Late"}));
    assert!(session.permission_events().is_empty());
    assert!(!session.live.is_waiting());

    // A request that crosses the cancellation is refused without a card.
    session.live.cancel();
    assert_eq!(session.replies.try_recv().unwrap()["method"], "session/cancel");
    session.live.handle_request(&session.conn, json!(38), "session/request_permission", &json!({
        "toolCall": sample_call(), "options": []
    }));
    assert_eq!(session.replies.try_recv().unwrap(), json!({
        "jsonrpc":"2.0", "id":38, "result":{"outcome":{"outcome":"cancelled"}}
    }));
    assert!(session.permission_events().is_empty());
    assert!(!session.live.is_waiting());
}

#[tokio::test]
async fn closing_the_session_answers_and_removes_the_card() {
    let mut session = Session::new("one");
    let card = session.request(sample_call());
    session.live.shutdown();
    assert_eq!(session.permission_events(), vec![json!({
        "type":"permission_resolved", "request_id":card["request_id"]
    })]);
    assert_eq!(session.replies.try_recv().unwrap()["id"], 37);
    assert!(session.replies.is_empty());
}

// The real routes over the in-memory session; no socket and no agent process.
async fn http(session: &Session, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    use tower::ServiceExt as _;
    let app = crate::routes::api().with_state(crate::state::AppState {
        port: 0,
        auth_token: "test".into(),
        external: session.manager.clone(),
        yuosd: yuosd_client::Client::new("missing-external-permission-test.sock"),
    });
    let request = axum::http::Request::builder()
        .method(method)
        .uri(format!("/external-agents/sessions/{path}"))
        .header("content-type", "application/json")
        .body(body.map_or_else(axum::body::Body::empty, |body| body.to_string().into()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() })
}

async fn decide(session: &Session, card: &Value, option: Option<&str>, sha: Option<&str>) -> (u16, Value) {
    let mut body = json!({"request_id":card["request_id"]});
    if let Some(option) = option {
        body["option_id"] = json!(option);
    }
    if let Some(sha) = sha {
        body["operation_sha256"] = json!(sha);
    }
    http(session, "POST", "one/permission", Some(body)).await
}

async fn details(session: &Session, card: &Value) -> (u16, Value) {
    let path = format!("one/permissions/{}", card["request_id"].as_str().unwrap());
    http(session, "GET", &path, None).await
}

fn check_error((status, body): (u16, Value), expected: u16, code: &str) {
    assert_eq!((status, body["code"].as_str().unwrap()), (expected, code));
    assert!(body["error"].as_str().is_some_and(|error| !error.is_empty()));
}

#[tokio::test]
async fn details_return_exactly_the_reviewed_operation() {
    let mut session = Session::new("one");
    let card = session.request(sample_call());
    assert_eq!(details(&session, &card).await, (200, json!({
        "request_id":card["request_id"], "review":"phone", "review_reason":[],
        "operation_json":SAMPLE, "operation_sha256":SAMPLE_SHA
    })));
}

#[tokio::test]
async fn the_computer_can_read_and_allow_a_40_kib_operation() {
    let mut session = Session::new("one");
    let mut call = sample_call();
    call["rawInput"]["command"] = json!("x".repeat(40 * 1024));
    let card = session.request(call);
    let (status, full) = details(&session, &card).await;
    assert_eq!((status, &full["review"]), (200, &json!("computer")));
    let text = full["operation_json"].as_str().unwrap();
    assert!(text == SAMPLE.replace("git status", &"x".repeat(40 * 1024)));
    let sha = yuos_agent_protocol::external_operation_sha256(text);
    assert_eq!(card["operation_sha256"], sha);
    assert_eq!(decide(&session, &card, Some("once"), Some(&sha)).await, (204, Value::Null));
    assert_eq!(session.replies.try_recv().unwrap()["result"]["outcome"],
        json!({"outcome":"selected","optionId":"once"}));
    assert!(session.replies.is_empty());
}

#[tokio::test]
async fn nobody_can_allow_an_operation_over_1_mib() {
    let mut session = Session::new("one");
    let mut call = sample_call();
    call["rawInput"]["command"] = json!("x".repeat(1024 * 1024));
    let card = session.request(call);
    let (status, full) = details(&session, &card).await;
    assert_eq!(status, 200);
    assert_eq!(full["review"], "none");
    assert_eq!(full["operation_json"], Value::Null);
    assert_eq!(full["operation_sha256"], card["operation_sha256"]);
    let sha = card["operation_sha256"].as_str();
    check_error(decide(&session, &card, Some("once"), sha).await, 409, "approval_too_long");
    check_error(decide(&session, &card, Some("once"), None).await, 409, "approval_too_long");
    assert!(session.replies.is_empty());
    assert!(session.live.is_waiting());
    assert_eq!(decide(&session, &card, None, None).await.0, 204);
    assert!(!session.live.is_waiting());
}

#[tokio::test]
async fn failed_decisions_keep_the_request_and_only_one_answer_is_sent() {
    let mut session = Session::new("one");
    let old = session.request(sample_call());
    session.update("tool_call_update", json!({
        "toolCallId":"call_7","rawInput":{"command":"git push","cwd":"/home/me/project"}
    }));
    let card = session.next_card();
    check_error(decide(&session, &old, Some("once"), Some(SAMPLE_SHA)).await, 409, "approval_changed");
    check_error(decide(&session, &card, Some("once"), None).await, 409, "approval_changed");
    check_error(decide(&session, &card, Some("always"), Some(PUSH_SHA)).await, 400, "invalid_request");
    assert!(session.replies.is_empty());
    assert!(session.permission_events().is_empty());
    assert_eq!(session.pending(), card);

    assert_eq!(decide(&session, &card, Some("once"), Some(PUSH_SHA)).await.0, 204);
    check_error(decide(&session, &card, Some("once"), Some(PUSH_SHA)).await, 404, "approval_not_pending");
    check_error(details(&session, &card).await, 404, "approval_not_pending");
    assert_eq!(session.replies.try_recv().unwrap()["id"], 37);
    assert!(session.replies.is_empty(), "the agent gets one answer");
    assert_eq!(session.permission_events().len(), 1);
}

#[tokio::test]
async fn only_refusals_may_omit_the_digest() {
    let mut session = Session::new("one");
    session.live.handle_request(&session.conn, json!(37), "session/request_permission", &json!({
        "toolCall": sample_call(),
        "options": [
            {"optionId":"always","kind":"allow_always","name":"Always"},
            {"optionId":"odd","kind":"future","name":"Odd"},
            {"optionId":"no","kind":"reject_once","name":"No"},
            {"optionId":"twice","kind":"reject_once","name":"No"},
            {"optionId":"twice","kind":"allow_once","name":"Yes"}
        ]
    }));
    let card = session.pending();
    for option in ["always", "odd", "twice"] {
        check_error(decide(&session, &card, Some(option), None).await, 409, "approval_changed");
    }
    assert_eq!(decide(&session, &card, Some("no"), None).await.0, 204);
    assert_eq!(session.replies.try_recv().unwrap()["result"]["outcome"],
        json!({"outcome":"selected","optionId":"no"}));
}

#[tokio::test]
async fn revoked_and_unknown_requests_are_not_pending() {
    let mut session = Session::new("one");
    check_error(details(&session, &json!({"request_id":"none"})).await, 404, "approval_not_pending");
    let card = session.request(sample_call());
    session.live.cancel();
    check_error(details(&session, &card).await, 404, "approval_not_pending");
    check_error(decide(&session, &card, Some("once"), Some(SAMPLE_SHA)).await, 404, "approval_not_pending");
    // A session without a process is not started just to answer.
    check_error(http(&session, "GET", "two/permissions/x", None).await, 404, "approval_not_pending");
    assert_eq!(session.manager.live.lock().unwrap().len(), 1);
}

impl Session {
    /// One line as the agent writes it, through the same parser and dispatch.
    fn receive(&self, line: &str) {
        let message = parse_message(line.as_bytes()).unwrap();
        match message.get("id").cloned() {
            Some(id) => self.live.handle_request(&self.conn, id, message["method"].as_str().unwrap(), &message["params"]),
            None => self.live.handle_update(&self.manager, &message["params"]["update"]),
        }
    }

    fn ask(&self, rpc: u64, call: Value) {
        self.receive(&json!({
            "jsonrpc":"2.0", "id":rpc, "method":"session/request_permission", "params":{
                "toolCall":call, "options":[{"optionId":"once","kind":"allow_once","name":"Allow once"}]
            }
        }).to_string());
    }

    fn pending_all(&self) -> Vec<Value> {
        let status = serde_json::to_value(self.live.status()).unwrap();
        status["pending_permissions"].as_array().unwrap().clone()
    }

    /// The cards a viewer ends up with after each event, as the desktop applies them.
    fn viewer(events: Vec<ExternalEvent>) -> Vec<Value> {
        let mut cards: Vec<Value> = Vec::new();
        for event in events {
            let event = serde_json::to_value(event).unwrap();
            let index = cards.iter().position(|card| card["request_id"] == event["request_id"]);
            match (event["type"].as_str().unwrap(), index) {
                ("permission_request", Some(index)) => cards[index] = event,
                ("permission_request", None) => cards.push(event),
                ("permission_resolved", Some(index)) => drop(cards.remove(index)),
                _ => {}
            }
        }
        cards
    }
}

fn field(card: &Value, index: usize) -> Value {
    operation(card)["fields"][index]["value"].clone()
}

#[tokio::test]
async fn adjacent_big_numbers_are_different_operations() {
    for (old, new) in [
        ("18446744073709551616", "18446744073709551617"),
        ("-9223372036854775809", "-9223372036854775810"),
        ("0.10000000000000000001", "0.10000000000000000002"),
    ] {
        for (before, after) in [
            (format!(r#"{{"amount":{old}}}"#), format!(r#"{{"amount":{new}}}"#)),
            (format!(r#"{{"nested":[{{"amount":{old}}}]}}"#), format!(r#"{{"nested":[{{"amount":{new}}}]}}"#)),
        ] {
            let mut session = Session::new("one");
            session.receive(&format!(concat!(
                r#"{{"jsonrpc":"2.0","id":37,"method":"session/request_permission","params":{{"#,
                r#""toolCall":{{"toolCallId":"x","rawInput":{}}},"#,
                r#""options":[{{"optionId":"once","kind":"allow_once","name":"Allow once"}}]}}}}"#
            ), before));
            let first = session.next_card();
            assert!(field(&first, 0).as_str().unwrap().contains(old));
            session.receive(&format!(concat!(
                r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"update":"#,
                r#"{{"sessionUpdate":"tool_call_update","toolCallId":"x","rawInput":{}}}}}}}"#
            ), after));
            let second = session.next_card();
            assert!(field(&second, 0).as_str().unwrap().contains(new));
            let stale = first["operation_sha256"].as_str();
            check_error(decide(&session, &first, Some("once"), stale).await, 409, "approval_changed");
            assert!(session.replies.is_empty());
            let current = second["operation_sha256"].as_str();
            assert_eq!(decide(&session, &second, Some("once"), current).await.0, 204);
            assert_eq!(session.replies.try_recv().unwrap()["id"], 37);
        }
    }
}

#[test]
fn numbers_in_events_still_round_trip() {
    for event in [
        ExternalEvent::Usage { used: u64::MAX, size: 7 },
        ExternalEvent::UserMessage { text: "t".into(), images: 2 },
        ExternalEvent::ToolCall {
            id: "x".into(), title: "T".into(), kind: "k".into(), status: "pending".into(),
            input: serde_json::from_str(r#"{"a":1.5,"b":18446744073709551617,"c":-3}"#).unwrap(),
        },
    ] {
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<ExternalEvent>(&text).unwrap(), event);
    }
}

#[tokio::test]
async fn ordinary_tool_events_preview_operations_that_are_too_long() {
    for (bytes, review) in [(40 * 1024, "computer"), (1024 * 1024 + 1, "none")] {
        let text = "x".repeat(bytes);
        let title = "t".repeat(bytes);
        let content = json!([{"type":"content","content":{"type":"text","text":text}}]);
        for (new, call) in [
            (true, json!({"toolCallId":"x","title":"T","rawInput":{"command":text}})),
            (true, json!({"toolCallId":"x","title":title,"kind":title,"rawInput":"v"})),
            (true, json!({"toolCallId":title,"title":"T","rawInput":"v"})),
            (false, json!({"toolCallId":"x","title":title})),
            (false, json!({"toolCallId":"x","rawInput":{"list":vec!["y".repeat(1000); bytes / 1000 + 1]}})),
            (false, json!({"toolCallId":"x","content":content})),
            (false, json!({"toolCallId":"x","content":[{"type":"diff","path":"/a","oldText":"","newText":text}]})),
        ] {
            let mut session = Session::new("one");
            if !new {
                session.update("tool_call", json!({"toolCallId":"x","title":"T","rawInput":"v"}));
            }
            session.update(if new { "tool_call" } else { "tool_call_update" }, call.clone());
            session.ask(37, json!({"toolCallId":call["toolCallId"]}));
            session.update("tool_call_update", json!({"toolCallId":call["toolCallId"],"status":"in_progress"}));

            let (log, _) = session.live.subscribe();
            for event in &log {
                let size = serde_json::to_string(event).unwrap().len();
                assert!(size < 20 * 1024, "{size} bytes in one event");
            }
            let ids: Vec<_> = log.iter().filter_map(|event| match event {
                ExternalEvent::ToolCall { id, .. } | ExternalEvent::ToolCallUpdate { id, .. } => Some(id),
                _ => None,
            }).collect();
            assert!(ids.windows(2).all(|pair| pair[0] == pair[1]), "one ID for the whole call");

            // The review keeps the original; only the events are shorter.
            let card = session.next_card();
            assert_eq!(card["review"], review);
            let (_, full) = details(&session, &card).await;
            assert_eq!(full["operation_sha256"], card["operation_sha256"]);
            assert_eq!(full["operation_json"].is_null(), review == "none");
            if let Some(json) = full["operation_json"].as_str() {
                assert!(json.len() > bytes);
                assert_eq!(card["operation_sha256"], yuos_agent_protocol::external_operation_sha256(json));
            }
        }
    }
}

#[tokio::test]
async fn shortened_tool_events_say_so_and_short_ones_are_unchanged() {
    let session = Session::new("one");
    let mut long = sample_call();
    long["rawInput"]["command"] = json!("x".repeat(40 * 1024));
    session.update("tool_call", long);
    session.update("tool_call", sample_call());
    session.update("tool_call_update", json!({
        "toolCallId":"call_7","content":[{"type":"content","content":{"type":"text","text":"done"}}]
    }));
    let (log, _) = session.live.subscribe();
    let log = serde_json::to_value(log).unwrap();
    assert!(log[0]["input"]["command"].as_str().unwrap().ends_with("x…"));
    assert_eq!(log[0]["input"]["cwd"], "/home/me/project");
    assert_eq!(log[1]["input"], sample_call()["rawInput"]);
    assert_eq!(log[2]["output"], "done");
}

#[tokio::test]
async fn a_restarted_call_drops_cached_details_from_every_pending_request() {
    let mut session = Session::new("one");
    session.update("tool_call", json!({"toolCallId":"x","title":"A","rawInput":{"command":"first"}}));
    session.ask(37, json!({"toolCallId":"x"}));
    session.ask(38, json!({"toolCallId":"x","rawInput":{"command":"own"}}));
    session.ask(39, json!({"toolCallId":"y","rawInput":"other"}));
    let before = session.pending_all();
    session.permission_events();
    session.update("tool_call", json!({"toolCallId":"x","title":"A2"}));
    let after = session.pending_all();
    assert_eq!(after[0]["request_id"], before[0]["request_id"]);
    assert_eq!(after[0]["review_reason"], json!(["missing_details"]));
    assert_eq!(after[0]["title"], "A2");
    assert_eq!(field(&after[1], 0), "own", "the request's own input stays");
    assert_eq!(after[2], before[2]);
    assert_eq!(session.permission_events(), after[..2]);

    session.ask(40, json!({"toolCallId":"x"}));
    let last = session.pending_all().pop().unwrap();
    assert_eq!(last["operation_sha256"], after[0]["operation_sha256"]);
    let stale = before[0]["operation_sha256"].as_str();
    check_error(decide(&session, &before[0], Some("once"), stale).await, 409, "approval_changed");
}

#[tokio::test]
async fn explicit_input_refreshes_requests_that_relied_on_the_cache() {
    let mut session = Session::new("one");
    session.update("tool_call", json!({"toolCallId":"x","title":"A","rawInput":{"command":"first"}}));
    session.ask(37, json!({"toolCallId":"x"}));
    session.ask(38, json!({"toolCallId":"x","rawInput":{"command":"second"}}));
    session.permission_events();
    let second = session.pending_all();
    assert_eq!((field(&second[0], 0), field(&second[1], 0)), (json!("second"), json!("second")));

    session.ask(39, json!({"toolCallId":"x","rawInput":{"command":"third"}}));
    let third = session.pending_all();
    assert_eq!(field(&third[0], 0), "third");
    assert_eq!(third[1], second[1], "its explicit input outranks another request's");
    assert_eq!(session.permission_events(), [third[0].clone(), third[2].clone()]);
    let stale = second[0]["operation_sha256"].as_str();
    check_error(decide(&session, &second[0], Some("once"), stale).await, 409, "approval_changed");
    assert!(session.replies.is_empty());

    // A later update replaces explicit fields too.
    session.update("tool_call_update", json!({"toolCallId":"x","rawInput":{"command":"fourth"}}));
    assert!(session.pending_all().iter().all(|card| field(card, 0) == "fourth"));
}

#[tokio::test]
async fn replay_live_events_and_status_agree_on_the_cards_and_their_order() {
    let mut session = Session::new("one");
    session.ask(37, json!({"toolCallId":"a","title":"A","rawInput":"a"}));
    session.ask(38, json!({"toolCallId":"b","title":"B","rawInput":"b"}));
    session.update("tool_call_update", json!({"toolCallId":"a","title":"A2"}));
    let status = session.pending_all();
    assert_eq!([&status[0]["title"], &status[1]["title"]], ["A2", "B"]);
    let mut live = Vec::new();
    while let Ok(event) = session.events.try_recv() {
        live.push(event);
    }
    assert_eq!(Session::viewer(live), status);
    let cards = |log: Vec<ExternalEvent>| -> Vec<Value> {
        let log = log.into_iter().map(|event| serde_json::to_value(event).unwrap());
        log.filter(|event| event["type"].as_str().unwrap().starts_with("permission_")).collect()
    };
    assert_eq!(cards(session.live.subscribe().0), status);

    // Declining one request, with no option, leaves the other alone.
    let body = json!({"request_id":status[0]["request_id"],"option_id":null});
    assert_eq!(http(&session, "POST", "one/permission", Some(body)).await.0, 204);
    assert_eq!(session.replies.try_recv().unwrap(), json!({
        "jsonrpc":"2.0", "id":37, "result":{"outcome":{"outcome":"cancelled"}}
    }));
    assert!(session.replies.is_empty());
    assert_eq!(session.pending_all(), status[1..]);
    assert_eq!(cards(session.live.subscribe().0), status[1..], "no resolved card in a replay");
}

#[tokio::test]
async fn malformed_decisions_get_the_common_error_body() {
    let mut session = Session::new("one");
    let card = session.request(sample_call());
    for body in [
        json!({"request_id":card["request_id"],"option_id":"once","operation_sha256":123}),
        json!({"request_id":card["request_id"],"option_id":7}),
        json!({"request_id":card["request_id"],"extra":true}),
        json!({"option_id":"once"}),
        json!([]),
    ] {
        check_error(http(&session, "POST", "one/permission", Some(body)).await, 400, "invalid_request");
    }
    assert!(session.replies.is_empty());
    assert!(session.permission_events().is_empty());
    assert_eq!(session.pending(), card);
}

/// The output of the last tool update, which live viewers and replays must share.
fn last_output(session: &mut Session) -> Option<String> {
    let mut live = None;
    while let Ok(event) = session.events.try_recv() {
        if let ExternalEvent::ToolCallUpdate { output, .. } = event {
            live = Some(output);
        }
    }
    let (log, _) = session.live.subscribe();
    let replayed = log.into_iter().rev().find_map(|event| match event {
        ExternalEvent::ToolCallUpdate { output, .. } => Some(output),
        _ => None,
    });
    assert_eq!(live, replayed);
    live.unwrap()
}

#[tokio::test]
async fn a_long_input_does_not_shorten_the_separate_tool_result() {
    let result = format!("{}END:42", "r".repeat(40 * 1024));
    let structured = json!({"exit":0,"stdout":result});
    for approved in [false, true] {
        for (raw, content, expected) in [
            (json!(result), Value::Null, result.clone()),
            (json!({"content":result}), Value::Null, result.clone()),
            (structured.clone(), Value::Null, structured.to_string()),
            // Content without text does not hide the result.
            (json!(result), json!([{"type":"terminal","terminalId":"t"}]), result.clone()),
        ] {
            let mut session = Session::new("one");
            let mut call = sample_call();
            call["rawInput"]["command"] = json!("x".repeat(40 * 1024));
            session.update("tool_call", call);
            if approved {
                let card = session.request(json!({"toolCallId":"call_7"}));
                assert_eq!(card["review"], "computer");
                let sha = card["operation_sha256"].as_str();
                assert_eq!(decide(&session, &card, Some("once"), sha).await.0, 204);
            }
            session.update("tool_call_update", json!({
                "toolCallId":"call_7","status":"completed","title":"t".repeat(4096),
                "rawOutput":raw,"content":content
            }));
            assert!(last_output(&mut session).unwrap() == expected, "the whole result arrives");
            let (log, _) = session.live.subscribe();
            let log = serde_json::to_string(&log).unwrap();
            assert!(!log.contains(&"x".repeat(2048)), "the input is still a preview");
            assert!(!log.contains(&"t".repeat(2048)), "the title is still a preview");
        }
    }
}

#[tokio::test]
async fn content_still_outranks_the_result_and_keeps_its_preview() {
    let long = "c".repeat(40 * 1024);
    for (input, text, expected_len) in [("ls", "shown", 5), (long.as_str(), "shown", 5), ("ls", long.as_str(), 16 * 1024)] {
        let mut session = Session::new("one");
        session.update("tool_call", json!({"toolCallId":"x","rawInput":input}));
        session.update("tool_call_update", json!({
            "toolCallId":"x","status":"completed","rawOutput":"result",
            "content":[{"type":"content","content":{"type":"text","text":text}}]
        }));
        let output = last_output(&mut session).unwrap();
        assert!(output.len() <= expected_len && output.starts_with(&text[..5]));
        assert_eq!(output.ends_with('…'), text.len() > expected_len);
    }
}
