use super::*;
use std::collections::VecDeque;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

pub(in crate::yuosd) const SESSION: &str = "0123456789abcdef01234567";
const TOKEN: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

/// What the bridge answers for a session it does not have.
pub(in crate::yuosd) const GONE: &str = r#"{"error":"Unknown external agent session","code":"not_found"}"#;

/// The request in M6 protocol 3.3, as a version 6 bridge reports it.
pub(in crate::yuosd) fn permission() -> Value {
    json!({
        "type": "permission_request",
        "request_id": "9f2c",
        "title": "Run command",
        "options": [
            {"id": "always", "name": "Always allow", "kind": "allow_always"},
            {"id": "once", "name": "Allow once", "kind": "allow_once"},
            {"id": "no", "name": "Decline", "kind": "reject_once"},
        ],
        "review": "phone",
        "review_reason": [],
        "operation_json": r#"{"tool_call_id":"call_7","kind":"execute","title":"Run command","fields":[{"name":"input.command","value":"git status"},{"name":"input.cwd","value":"/home/me/project"}]}"#,
        "operation_sha256": "ef4cd8679a14650a475014096e0abb25e44018ab87626982fdd0599debc7b556",
    })
}

pub(in crate::yuosd) fn status(pending: &[Value]) -> String {
    json!({"running": true, "ready": true, "reply": "", "stop_reason": null, "error": null,
           "pending_permissions": pending})
    .to_string()
}

struct Answer {
    status: u16,
    /// The whole version header line, or nothing.
    version: String,
    body: String,
}

/// A loopback listener published like the desktop bridge. It gives the queued
/// answers in turn, hangs up when there is none, and records each request.
pub(in crate::yuosd) struct Bridge {
    answers: Arc<Mutex<VecDeque<Answer>>>,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Bridge {
    pub(in crate::yuosd) fn start(uid: u32) -> Self {
        let runtime = runtime_dir(uid);
        assert!(runtime.starts_with(std::env::temp_dir()), "the bridge must stay in the test's directory");
        let dir = runtime.join("yuos-agent-bridge");
        std::fs::create_dir_all(&dir).unwrap();
        for dir in [&runtime, &dir] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let file = dir.join("endpoint.json");
        let port = listener.local_addr().unwrap().port();
        std::fs::write(&file, json!({"port": port, "token": TOKEN}).to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let bridge = Self { answers: Arc::default(), requests: Arc::default() };
        let (answers, requests) = (bridge.answers.clone(), bridge.requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let (head, body) = read_request(&mut stream);
                let line = head.lines().next().unwrap().rsplit_once(' ').unwrap().0.to_string();
                let head = head.to_ascii_lowercase();
                let accepted = head.contains("\r\nx-yuos-agent-protocol-version: 6\r\n")
                    && head.contains(&format!("\r\nauthorization: bearer {TOKEN}\r\n"));
                requests.lock().unwrap().push((line, body));
                let answer = if accepted {
                    answers.lock().unwrap().pop_front()
                } else {
                    panic!("wrong protocol version or token: {head}")
                };
                if let Some(Answer { status, version, body }) = answer {
                    write!(
                        stream,
                        "HTTP/1.1 {status} Test\r\n{version}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                }
            }
        });
        bridge
    }

    pub(in crate::yuosd) fn answer(&self, status: u16, body: impl ToString) {
        self.answer_in(Some("6"), status, body);
    }

    fn answer_in(&self, version: Option<&str>, status: u16, body: impl ToString) {
        let version = version.map_or_else(String::new, |version| format!("X-YuOS-Agent-Protocol-Version: {version}\r\n"));
        self.answers.lock().unwrap().push_back(Answer { status, version, body: body.to_string() });
    }

    /// The requests since the last call: method and path, then the JSON body.
    pub(in crate::yuosd) fn requests(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

fn read_request(stream: &mut TcpStream) -> (String, Value) {
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0; 4096];
        let count = stream.read(&mut chunk).unwrap();
        assert!(count > 0, "the client closed before finishing its request");
        bytes.extend_from_slice(&chunk[..count]);
        let text = String::from_utf8_lossy(&bytes);
        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, value)| value.trim().parse().unwrap());
        if body.len() >= length {
            return (format!("{head}\r\n"), serde_json::from_str(body).unwrap_or(Value::Null));
        }
    }
}

/// Runs `test` against a stand-in bridge in a private data directory.
fn with_bridge(test: impl FnOnce(u32, &Bridge)) {
    let _lock = crate::test_env::lock_env();
    let root = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", root.path());
    let uid = unsafe { libc::geteuid() };
    test(uid, &Bridge::start(uid));
}

#[test]
fn f3_core_bridge_requests_speak_version_six_and_carry_the_reviewed_digest() {
    with_bridge(|uid, bridge| {
        let request = permission();
        bridge.answer(200, status(&[json!({"request_id": "other"}), request.clone()]));
        assert_eq!(pending_permission(uid, SESSION, "9f2c").unwrap(), request);
        bridge.answer(204, "");
        decide_permission(uid, SESSION, "9f2c", "once", "ab12").unwrap();
        assert_eq!(
            bridge.requests(),
            [
                (format!("GET /api/external-agents/sessions/{SESSION}/status"), Value::Null),
                (
                    format!("POST /api/external-agents/sessions/{SESSION}/permission"),
                    json!({"request_id": "9f2c", "option_id": "once", "operation_sha256": "ab12"}),
                ),
            ]
        );
    });
}

#[test]
fn f3_core_bridge_failures_keep_only_known_codes() {
    with_bridge(|uid, bridge| {
        let decide = || decide_permission(uid, SESSION, "9f2c", "once", "ab12").unwrap_err();
        for (status, code) in [(409, "approval_changed"), (409, "approval_too_long"), (404, "approval_not_pending")] {
            bridge.answer(status, json!({"error": "请求 text", "code": code, "hint": "private"}));
            let refusal = decide();
            assert_eq!(refusal.code.map(ApprovalCode::as_str), Some(code));
            assert_eq!(refusal.message, "请求 text");
        }
        for (status, body, message) in [
            (426, json!({"error": "old", "code": "incompatible_protocol_version"}).to_string(), "old"),
            (400, json!({"error": "approval_changed", "code": "invalid_request"}).to_string(), "approval_changed"),
            (409, json!({"error": "x", "data": {"code": "approval_changed"}}).to_string(), "x"),
            (502, "approval_changed".into(), "the desktop Agent bridge refused the request (502)"),
            (500, String::new(), "the desktop Agent bridge refused the request (500)"),
        ] {
            bridge.answer(status, body);
            let refusal = decide();
            assert_eq!((refusal.code, refusal.message.as_str()), (None, message));
        }
        // It hung up after reading the decision: nobody knows the outcome.
        assert_eq!(decide().code, None);
        assert_eq!(bridge.requests().len(), 9, "a decision is never sent again");
    });
}

#[test]
fn f3_core_bridge_status_tells_a_missing_request_from_a_broken_reply() {
    with_bridge(|uid, bridge| {
        bridge.answer(200, status(&[]));
        let gone = pending_permission(uid, SESSION, "9f2c").unwrap_err();
        assert_eq!(gone.code, Some(ApprovalCode::NotPending));
        for body in ["{\"pending_permissions\":[", "{}", ""] {
            bridge.answer(200, body);
            let broken = pending_permission(uid, SESSION, "9f2c").unwrap_err();
            assert_eq!((broken.code, broken.message.as_str()), (None, MALFORMED));
        }
    });
}

#[test]
fn f3_core_only_a_missing_session_means_not_pending() {
    with_bridge(|uid, bridge| {
        let pending = || pending_permission(uid, SESSION, "9f2c").unwrap_err();
        bridge.answer(404, GONE);
        assert_eq!(pending().code, Some(ApprovalCode::NotPending));
        for (status, body) in [
            (404, json!({"error": "Unknown external agent session"})),
            (404, json!({"error": "x", "code": "other"})),
            (500, json!({"error": "x", "code": "not_found"})),
        ] {
            bridge.answer(status, body);
            assert_eq!(pending().code, None);
        }
        // Calls that are not about an approval keep the bridge's own meaning.
        bridge.answer(404, GONE);
        let other = call(uid, "GET", &format!("/external-agents/sessions/{SESSION}/status"), None).unwrap_err();
        assert_eq!((other.code, other.message.as_str()), (None, "Unknown external agent session"));
    });
}

#[test]
fn f3_core_approval_replies_must_be_in_version_six() {
    with_bridge(|uid, bridge| {
        let pending = || pending_permission(uid, SESSION, "9f2c");
        let decide = || decide_permission(uid, SESSION, "9f2c", "once", "ab12");
        for version in [None, Some("5"), Some("7"), Some("six"), Some("")] {
            bridge.answer_in(version, 200, status(&[permission()]));
            let refusal = pending().unwrap_err();
            assert_eq!((refusal.code, refusal.message.as_str()), (None, OTHER_VERSION), "{version:?}");
            for (status, body) in [(204, ""), (409, r#"{"error":"x","code":"approval_changed"}"#), (404, GONE)] {
                bridge.answer_in(version, status, body);
                let refusal = decide().unwrap_err();
                assert_eq!((refusal.code, refusal.message.as_str()), (None, OTHER_VERSION), "{version:?}");
            }
            assert_eq!(bridge.requests().len(), 4, "nothing is sent again");
            // A refusal of our version explains itself, whichever version it is in.
            bridge.answer_in(version, 426, r#"{"error":"supported range is 7..=7","code":"incompatible_protocol_version"}"#);
            let refusal = pending().unwrap_err();
            assert_eq!((refusal.code, refusal.message.as_str()), (None, "supported range is 7..=7"));
            bridge.requests();
        }
        bridge.answer_in(None, 200, "[]");
        assert_eq!(call(uid, "GET", "/external-agents", None).unwrap(), json!([]));
    });
}

fn decline(uid: u32) -> Result<Value, (u16, Value)> {
    use crate::agent::web::{routes::external_agents::decline, state::AppState};
    use axum::extract::{Json, Path, State};

    let state = AppState::new(crate::config::AgentConfig::default(), uid);
    let body = serde_json::from_value(json!({"request_id": "9f2c"})).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(decline(State(state), Path(SESSION.into()), Json(body)))
        .map(|Json(body)| body)
        .map_err(|(status, Json(body))| (status.as_u16(), body))
}

#[test]
fn f3_core_web_decline_checks_the_session_and_the_reply_version() {
    with_bridge(|uid, bridge| {
        bridge.answer(404, GONE);
        let gone = json!({"error": "Unknown external agent session", "code": "approval_not_pending"});
        assert_eq!(decline(uid), Err((404, gone)));
        for (status, body) in [(404, json!({"error": "x", "code": "other"})), (500, json!({"error": "x", "code": "not_found"}))] {
            bridge.answer(status, body);
            assert_eq!(decline(uid), Err((status, json!({"error": "x"}))));
        }
        assert_eq!(bridge.requests().len(), 3, "a failed status lookup declines nothing");

        for version in [None, Some("5")] {
            bridge.answer_in(version, 200, status(&[permission()]));
            assert_eq!(decline(uid), Err((502, json!({"error": OTHER_VERSION}))));
            bridge.answer(200, status(&[permission()]));
            bridge.answer_in(version, 204, "");
            assert_eq!(decline(uid), Err((502, json!({"error": OTHER_VERSION}))));
            bridge.answer_in(version, 426, json!({"error": "old", "code": "incompatible_protocol_version"}));
            assert_eq!(decline(uid), Err((426, json!({"error": "old"}))));
        }
    });
}

#[test]
fn f3_core_web_decline_reports_a_handled_request_without_naming_a_digest() {
    with_bridge(|uid, bridge| {
        bridge.answer(200, status(&[permission()]));
        bridge.answer(204, "");
        assert_eq!(decline(uid).unwrap(), json!({"ok": true}));
        assert_eq!(bridge.requests()[1].1, json!({"request_id": "9f2c", "option_id": "no"}));

        for (code, expected) in [
            ("approval_not_pending", json!({"error": "gone", "code": "approval_not_pending"})),
            ("not_found", json!({"error": "gone"})),
        ] {
            bridge.answer(200, status(&[]));
            bridge.answer(404, json!({"error": "gone", "code": code, "hint": "private"}));
            assert_eq!(decline(uid), Err((404, expected)));
        }
    });
}
