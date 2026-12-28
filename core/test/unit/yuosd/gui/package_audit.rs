use super::*;
use serde_json::json;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

const SESSION: &str = "gui-session-1";
const INVOCATION: &str = "0123456789abcdef0123456789abcdef";
const PACKAGE: &str = "private-package-name";
const VERSION: &str = "9.9-private-version";

/// Points both logs at a directory until dropped. Tests run one at a time.
struct DataDir(Option<OsString>);

impl DataDir {
    fn new(path: &Path) -> Self {
        let previous = std::env::var_os("YUOS_DATA_DIR");
        std::env::set_var("YUOS_DATA_DIR", path);
        Self(previous)
    }
}

impl Drop for DataDir {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => std::env::set_var("YUOS_DATA_DIR", value),
            None => std::env::remove_var("YUOS_DATA_DIR"),
        }
    }
}

fn params(mode: &str) -> Value {
    json!({
        "session": SESSION, "invocation_id": INVOCATION, "mode": mode,
        "action": "remove", "packages": [PACKAGE], "version": VERSION,
    })
}

fn client() -> ClientIdentity {
    let mut client = ClientIdentity::unknown();
    (client.pid, client.uid, client.gid) = (Some(4242), Some(1000), Some(1000));
    client.app_official = Some(false);
    client
}

fn id() -> RequestId {
    RequestId::parse("request-1").unwrap()
}

fn lines(path: &Path) -> Vec<Value> {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Err(error) => {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            Vec::new()
        }
    }
}

/// The records of the audit log and of the operation journal.
fn logs() -> (Vec<Value>, Vec<Value>) {
    (
        lines(&crate::paths::yuosd_audit_log_path()),
        lines(&crate::paths::system_operations_log_path()),
    )
}

fn expected_request(mode: &str) -> Value {
    json!({
        "command": "gui.package.intent",
        "params": {
            "session": SESSION, "invocation_id": INVOCATION, "mode": mode,
            "action": "remove", "packages": {"type": "array", "len": 1},
        },
        "params_kind": "object",
        "params_omitted": 1,
    })
}

/// The request and the outcome, which the audit log writes into the record itself.
fn audited(record: &Value) -> (Value, Value) {
    let pick = |names: &[&str]| {
        let fields = names
            .iter()
            .filter_map(|name| Some((name.to_string(), record.get(*name)?.clone())));
        Value::Object(fields.collect())
    };
    (
        pick(&["command", "params", "params_kind", "params_omitted"]),
        pick(&["ok", "error"]),
    )
}

async fn answer(result: Result<Value, BrokerError>) -> Response {
    recorded(id(), params("submit"), &client(), |_| async { result }).await
}

#[tokio::test]
async fn a_success_is_recorded_once_in_both_logs() {
    let directory = tempfile::tempdir().unwrap();
    let _data = DataDir::new(directory.path());
    let mut calls = Vec::new();
    let reply = json!({"status": "accepted", "request_id": "abc"});
    let response = recorded(id(), params("submit"), &client(), |given| {
        calls.push(given);
        std::future::ready(Ok(reply.clone()))
    })
    .await;
    assert_eq!(calls, vec![params("submit")]);
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        serde_json::to_value(Response::ok(id(), reply)).unwrap()
    );
    let (audit, journal) = logs();
    assert_eq!((audit.len(), journal.len()), (1, 1));
    assert_eq!(audit[0]["event"], "yuosd.request");
    let expected = (expected_request("submit"), json!({"ok": true}));
    assert_eq!(audited(&audit[0]), expected);
    assert_eq!(journal[0]["source"], "yuosd.request");
    assert_eq!(journal[0]["operation"], "gui.package.intent");
    assert_eq!(journal[0]["request"], expected_request("submit"));
    assert_eq!(journal[0]["ok"], true);
    for record in [&audit[0], &journal[0]] {
        let expected = json!({"pid": 4242, "uid": 1000, "gid": 1000});
        assert_eq!(record["client"], expected);
    }
}

#[tokio::test]
async fn the_projection_is_the_one_of_the_public_route() {
    let directory = tempfile::tempdir().unwrap();
    let _data = DataDir::new(directory.path());
    for mode in ["submit", "status"] {
        recorded(id(), params(mode), &client(), |_| async {
            Ok(json!({"status": "accepted"}))
        })
        .await;
    }
    let (audit, journal) = logs();
    assert_eq!((audit.len(), journal.len()), (2, 2));
    for (index, mode) in ["submit", "status"].into_iter().enumerate() {
        let facts = crate::audit_policy::request_facts("gui.package.intent", &params(mode));
        let facts = serde_json::to_value(facts).unwrap();
        assert_eq!(facts, expected_request(mode));
        assert_eq!(audited(&audit[index]).0, facts);
        assert_eq!(journal[index]["request"], facts);
    }
}

#[tokio::test]
async fn a_failure_keeps_its_answer_and_is_recorded_with_its_class() {
    let data = json!({"approval_requests": ["ap-secret"]});
    for (error, code, class) in [
        (
            BrokerError::authorization("no"),
            "not_authorized",
            "authorization_denied",
        ),
        (
            BrokerError::authorization_required("ask", data),
            "not_authorized",
            "approval_required",
        ),
        (
            BrokerError::unavailable("busy"),
            "unavailable",
            "subsystem_unavailable",
        ),
        (
            BrokerError::execution("broke"),
            "execution_failed",
            "unclassified",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let _data = DataDir::new(directory.path());
        let expected = Response::handler_error(id(), error.clone());
        let response = answer(Err(error)).await;
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        let outcome = serde_json::to_value(expected.audit_facts()).unwrap();
        let (audit, journal) = logs();
        assert_eq!((audit.len(), journal.len()), (1, 1), "{code}");
        assert_eq!(audited(&audit[0]), (expected_request("submit"), outcome));
        assert_eq!(audit[0]["error"]["code"], code);
        assert_eq!(audit[0]["error"]["class"], class);
        assert_eq!(journal[0]["ok"], false);
        assert_eq!(journal[0]["error"]["code"], code);
        assert_eq!(journal[0]["error"]["class"], class);
        let both = format!("{}{}", audit[0], journal[0]);
        assert!(!both.contains("ap-secret"), "{both}");
    }
}

#[tokio::test]
async fn no_log_holds_package_names_versions_or_the_reply() {
    let directory = tempfile::tempdir().unwrap();
    let _data = DataDir::new(directory.path());
    answer(Ok(
        json!({"status": "transaction", "transaction": {"error": "reply-text"}}),
    ))
    .await;
    let (audit, journal) = logs();
    assert_eq!((audit.len(), journal.len()), (1, 1));
    for record in [&audit[0], &journal[0]] {
        let text = record.to_string();
        for hidden in [PACKAGE, VERSION, "reply-text"] {
            assert!(!text.contains(hidden), "{text}");
        }
    }
}

#[tokio::test]
async fn the_record_follows_the_request_and_covers_its_whole_duration() {
    let directory = tempfile::tempdir().unwrap();
    let _data = DataDir::new(directory.path());
    recorded(id(), params("submit"), &client(), |_| async {
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(logs(), (vec![], vec![]));
        Ok(json!({"status": "accepted"}))
    })
    .await;
    let (audit, journal) = logs();
    assert_eq!((audit.len(), journal.len()), (1, 1));
    assert!(audit[0]["duration_ms"].as_u64().unwrap() >= 60);
    assert_eq!(audit[0]["duration_ms"], journal[0]["duration_ms"]);
}

#[tokio::test]
async fn an_unwritable_log_does_not_change_the_answer() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("file");
    std::fs::write(&file, "").unwrap();
    let _data = DataDir::new(&file);
    let reply = json!({"status": "accepted"});
    let response = answer(Ok(reply.clone())).await;
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        serde_json::to_value(Response::ok(id(), reply)).unwrap()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
}
