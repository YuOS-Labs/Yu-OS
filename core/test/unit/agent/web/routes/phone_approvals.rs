use super::*;

#[tokio::test]
async fn enrollment_requires_integer_version_two_before_broker_call() {
    for version in [
        None,
        Some(Value::Null),
        Some(json!(1)),
        Some(json!(3)),
        Some(json!("2")),
        Some(json!(2.0)),
        Some(json!(true)),
    ] {
        let mut body = json!({"name":"Test phone","public_key":"invalid","method":"face"});
        if let Some(version) = version {
            body["code_version"] = version;
        }
        let (status, Json(error)) = enroll(Json(body)).await.unwrap_err();
        assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
        assert_eq!(
            error,
            json!({"code":"version_mismatch","error":"请更新手机上的 Yu"})
        );
    }
}

#[test]
fn rejected_enrollment_keeps_bad_request_and_gets_a_code() {
    let (status, Json(error)) = enrollment_error((
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"invalid public key"})),
    ));
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        error,
        json!({"error":"invalid public key","code":"invalid_enrollment"})
    );
}

use crate::yuosd::protocol::{encode_response, BrokerError, Request, Response};
use crate::yuosd::transport::{peer, PeerStream, ReadOutcome};
use crate::yuosd::wire::{MAX_REQUEST_BYTES, PROTOCOL_VERSION};
use std::os::fd::AsRawFd;
use tokio::net::UnixListener;

// Only the selected test in the child can see the substitute broker.
async fn f3_core_isolated<F: std::future::Future<Output = ()>>(test: impl FnOnce(UnixListener) -> F) {
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    if std::env::var("YUOS_F3_CORE_WEB").as_deref() == Ok(name) {
        let dir = std::env::current_dir().unwrap();
        assert!(dir.starts_with(std::env::temp_dir()));
        let socket = dir.join("test.sock");
        assert_eq!(crate::yuosd::config::socket_path(), socket);
        let listener = UnixListener::bind(socket).unwrap();
        peer::enable_credential_passing(listener.as_raw_fd()).unwrap();
        return test(listener).await;
    }

    let dir = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", name, "--include-ignored", "--test-threads=1"])
        .current_dir(dir.path())
        .env_clear()
        .env("HOME", dir.path())
        .env("YUOS_F3_CORE_WEB", name)
        .env("YUOSD_SOCKET", dir.path().join("test.sock"))
        .kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(10), child.output())
        .await.expect("timed out waiting for the Web test").unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && stdout.contains("1 passed;"),
        "{stdout}{}", String::from_utf8_lossy(&output.stderr));
}

fn f3_core_body(command: Command) -> Value {
    match command {
        Command::PhoneApprovalChallenge => json!({
            "id":"ap-17", "phone":"ph-17", "choice":"allow_once",
            "statement_version":2, "revision":"9007199254740993"
        }),
        Command::PhoneApprovalChallengeAgent => json!({
            "session":"0123456789abcdef01234567", "request":"9f2c", "phone":"ph-17",
            "statement_version":2,
            "operation_sha256":"ef4cd8679a14650a475014096e0abb25e44018ab87626982fdd0599debc7b556"
        }),
        Command::PhoneApprovalSign => json!({"challenge":"a7".repeat(16), "signature":"dGVzdA"}),
        Command::PhoneApprovalEnroll => json!({
            "name":"Test phone", "method":"face", "public_key":format!("{}BAQ", "BAQE".repeat(21)),
            "code_version":2
        }),
        _ => unreachable!(),
    }
}

async fn f3_core_invoke(command: Command, body: Value) -> Reply {
    match command {
        Command::PhoneApprovalChallenge => challenge(Json(body)).await,
        Command::PhoneApprovalChallengeAgent => challenge_agent(Json(body)).await,
        Command::PhoneApprovalSign => sign(Json(body)).await,
        Command::PhoneApprovalEnroll => enroll(Json(body)).await,
        _ => unreachable!(),
    }
}

async fn f3_core_exchange(
    listener: &UnixListener,
    command: Command,
    answer: Option<Result<Value, BrokerError>>,
) -> Reply {
    let mut expected = f3_core_body(command);
    let web = f3_core_invoke(command, expected.clone());
    if command == Command::PhoneApprovalChallenge {
        expected["revision"] = json!(9_007_199_254_740_993_u64);
    }
    let broker = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut peer = PeerStream::new(stream).unwrap();
        let ReadOutcome::Frame(frame) = peer.read_request(MAX_REQUEST_BYTES).await.unwrap() else {
            panic!("Web handler closed before sending the request");
        };
        let request: Request = serde_json::from_slice(&frame.body).unwrap();
        assert_eq!(request.v, PROTOCOL_VERSION);
        assert_eq!(request.command, command);
        assert_eq!(request.params, expected);
        let response = match answer {
            Some(Ok(value)) => Response::ok(request.id, value),
            Some(Err(error)) => Response::handler_error(request.id, error),
            None => return, // Disconnect after reading a complete request.
        };
        peer.write_response(&encode_response(&response).unwrap()).await.unwrap();
    };
    tokio::join!(web, broker).0
}

#[tokio::test]
#[ignore = "F-3 reject unsupported statement versions before contacting yuosd"]
async fn f3_core_web_requires_integer_two_on_both_challenges() {
    f3_core_isolated(|listener| async move {
        let mut forwarded = Vec::new();
        for cmd in [Command::PhoneApprovalChallenge, Command::PhoneApprovalChallengeAgent] {
            for version in [None, Some(json!(1)), Some(json!(3)), Some(json!("2")),
                            Some(json!(2.0)), Some(json!(true)), Some(Value::Null)] {
                let mut body = f3_core_body(cmd);
                body.as_object_mut().unwrap().remove("statement_version");
                if let Some(value) = &version {
                    body["statement_version"] = value.clone();
                }
                let reply = tokio::select! {
                    connection = listener.accept() => {
                        drop(connection.unwrap());
                        forwarded.push((cmd, version));
                        continue;
                    }
                    result = f3_core_invoke(cmd, body) => result,
                };
                let (status, Json(error)) = reply.unwrap_err();
                assert_eq!(status, StatusCode::UPGRADE_REQUIRED, "{cmd} {version:?}");
                assert_eq!(error, json!({"code":"version_mismatch","error":"请更新手机上的 Yu"}));
            }
        }
        assert!(forwarded.is_empty(), "expected local 426, forwarded {forwarded:?}");
    }).await;
}

#[tokio::test]
async fn f3_core_web_forwards_exact_requests_and_keeps_enrollment_and_disconnects() {
    f3_core_isolated(|listener| async move {
        for cmd in [Command::PhoneApprovalChallenge, Command::PhoneApprovalChallengeAgent] {
            let reply = json!({"challenge":"a7".repeat(16), "statement":"eyJ4IjoxfQ"});
            let Json(actual) = f3_core_exchange(&listener, cmd, Some(Ok(reply.clone()))).await.unwrap();
            assert_eq!(actual, reply);
        }
        let error = BrokerError::with_data("bad point", json!({"private":"omitted"}));
        let (status, Json(body)) = f3_core_exchange(&listener, Command::PhoneApprovalEnroll,
            Some(Err(error))).await.unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, json!({"error":"bad point", "code":"invalid_enrollment"}));
        let (status, _) = f3_core_exchange(&listener, Command::PhoneApprovalSign, None).await.unwrap_err();
        assert_eq!(status, StatusCode::BAD_GATEWAY);
    }).await;
}

const F3_CORE_ERRORS: [(Command, &str, u16); 5] = [
    (Command::PhoneApprovalChallenge, "approval_changed", 409),
    (Command::PhoneApprovalChallengeAgent, "approval_computer_only", 409),
    (Command::PhoneApprovalChallengeAgent, "approval_too_long", 409),
    (Command::PhoneApprovalSign, "approval_expired", 410),
    (Command::PhoneApprovalSign, "approval_not_pending", 404),
];

#[tokio::test]
async fn f3_core_web_does_not_infer_approval_errors_from_messages_or_unrelated_data() {
    f3_core_isolated(|listener| async move {
        for data in [json!({"code":"approval_unknown","private":17}),
                     json!({"other":{"code":"approval_changed"}})] {
            let error = BrokerError::with_data("approval_expired", data);
            let (status, Json(body)) = f3_core_exchange(&listener, Command::PhoneApprovalSign,
                Some(Err(error))).await.unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"], "approval_expired");
            assert!(body.as_object().unwrap().keys().all(|key| key == "error" || key == "code"));
            if let Some(code) = body.get("code") {
                assert!(code.is_string() && !F3_CORE_ERRORS.iter().any(|(_, known, _)| code == known));
            }
        }
    }).await;
}

#[tokio::test]
#[ignore = "F-3 map structured approval codes to Web errors independently of the display text"]
async fn f3_core_web_propagates_all_five_approval_errors() {
    f3_core_isolated(|listener| async move {
        let mut mismatches = Vec::new();
        for (command, code, http) in F3_CORE_ERRORS {
            for (message, data) in [
                ("The request changed", json!({"code":code})),
                ("此批准已过期，请重试。", json!({"code":code, "private":"omit"})),
            ] {
                let error = BrokerError::with_data(message, data);
                let (status, Json(body)) = f3_core_exchange(&listener, command, Some(Err(error)))
                    .await.unwrap_err();
                if status.as_u16() != http || body != json!({"code":code,"error":message}) {
                    mismatches.push((code, http, status, body));
                }
            }
        }
        assert!(mismatches.is_empty(), "{mismatches:?}");
    }).await;
}
