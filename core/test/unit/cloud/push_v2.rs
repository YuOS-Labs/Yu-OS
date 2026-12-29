// Use the real notification subscriber and a local stand-in at each end.
use super::{computer, isolated, key, seed};
use crate::cloud::{noise_params, now, push, relay::Ctx, unb64};
use crate::yuosd::{protocol::{Request, Response}, routes::Command, transport::frame, wire};
use axum::{body::Bytes, http::{HeaderMap, StatusCode}, routing::post, Json, Router};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, UnixListener}, sync::mpsc};

// Public fixture from the cross-platform push example. The two private
// inputs are just 32 repetitions of 0x11 and 0x22 respectively.
const PC: &str = "e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxM";
const PHONE: &str = "D6poTtKIZ7l_Smot7l34zpdOdrcBjj8iocTPJnhXDyA";

async fn reply(socket: &UnixListener, expected: Command, result: Value) {
    let (mut client, _) = socket.accept().await.unwrap();
    let mut header = [0; wire::HEADER_BYTES];
    client.read_exact(&mut header).await.unwrap();
    let n = frame::parse_header(&header, wire::KIND_REQUEST, 65536).unwrap();
    let mut body = vec![0; n];
    client.read_exact(&mut body).await.unwrap();
    let req: Request = serde_json::from_slice(&body).unwrap();
    assert_eq!(req.command, expected);
    let answer = serde_json::to_vec(&Response::ok(req.id, result)).unwrap();
    client.write_all(&frame::encode_frame(wire::KIND_RESPONSE, &answer)).await.unwrap();
}

fn open_item(item: &Value) -> Value {
    assert_eq!(item["phone_public_key"], PHONE);
    let id = item["message_id"].as_str().unwrap();
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    let encoded = item["ciphertext"].as_str().unwrap();
    assert!(encoded.len() <= 3063);
    let envelope = unb64(encoded).unwrap();
    assert_eq!(envelope[0], 2);
    let mut receiver = snow::Builder::new(noise_params("Noise_X_25519_ChaChaPoly_SHA256"))
        .local_private_key(&[0x22; 32]).unwrap()
        .prologue(b"yuos-push-v2").unwrap().build_responder().unwrap();
    let mut text = [0; 2200];
    let n = receiver.read_message(&envelope[1..], &mut text).unwrap();
    assert!(receiver.is_handshake_finished());
    assert_eq!(receiver.get_remote_static().unwrap(), unb64(PC).unwrap());
    let v: Value = serde_json::from_slice(&text[..n]).unwrap();
    assert_eq!(v["v"], 2);
    assert_eq!(v["message_id"], id);
    let sent = v["sent_at"].as_u64().unwrap();
    assert!(sent.abs_diff(now()) <= 60);
    assert_eq!(v["expires_at"], sent + 86400);
    assert_eq!(v["kind"], "approval.waiting");
    assert!(v["title"].as_str().unwrap().len() <= 200);
    assert!(v["body"].as_str().unwrap().len() <= 1500);
    v
}

fn exercise(mode: &'static str) {
    crate::crypto::install_tls_provider();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let socket = UnixListener::bind(crate::yuosd::config::socket_path()).unwrap();
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut pc = computer();
        pc.private_key = key(0x11);
        pc.public_key = PC.into();
        pc.server = format!("http://{}", http.local_addr().unwrap());
        let auth = pc.authorization();
        seed("phones.json", &json!({"version":2, "phones":[
            {"public_key":PHONE, "added_at":1, "via":["cloud"]},
            {"public_key":key(0x33), "added_at":1, "via":["direct"]}
        ]}));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let app = Router::new().route("/v1/push", post(move |headers: HeaderMap, data: Bytes| {
            let tx = tx.clone();
            async move {
                let count = serde_json::from_slice::<Value>(&data).unwrap()["items"].as_array().unwrap().len();
                tx.send((headers, data, tokio::time::Instant::now())).unwrap();
                let (code, body) = match mode {
                    "unavailable" => (503, json!({"code":"push_unavailable"})),
                    "error" => (502, json!({})),
                    "timeout" => std::future::pending().await,
                    "incomplete" => (200, json!({"results":[]})),
                    "denied" => (403, json!({"code":"push_not_allowed"})),
                    "version" => (426, json!({"code":"version_mismatch"})),
                    "rejected" => (200, json!({"results":[{"status":"rejected","code":"no_push_token"}]})),
                    _ => (200, json!({"results":vec![json!({"status":"accepted"});count]})),
                };
                (StatusCode::from_u16(code).unwrap(), Json(body))
            }
        }));
        let server = tokio::spawn(async move { axum::serve(http, app).await.unwrap() });
        let ctx = Ctx::new(pc, Router::new(), 1000, None).unwrap();
        let worker = tokio::spawn(push::run(Arc::new(ctx)));
        reply(&socket, Command::NotificationList, json!({"cursor":1})).await;
        let event = json!({"change":"created","notification":{
            "id":"n-1","kind":"approval.waiting","title":"需要批准","body":"Yu 正在等待",
            "state":"unread","delivery_policy":"immediate"
        }});
        let mut changes = vec![event.clone()];
        if mode == "batch" {
            for i in 2..=21 {
                let mut next = event.clone();
                next["notification"]["id"] = json!(format!("n-{i}"));
                next["notification"]["title"] = json!("中".repeat(90));
                next["notification"]["body"] = json!("\u{1}\"".repeat(900));
                changes.push(next);
            }
            for (field, value) in [("kind","a".repeat(65)), ("id","b".repeat(129)), ("state","read".into())] {
                let mut invalid = event.clone();
                invalid["notification"][field] = json!(value);
                changes.push(invalid);
            }
        }
        reply(&socket, Command::NotificationSubscribe, json!({"cursor":2,"changes":changes})).await;
        let retry = matches!(mode, "unavailable" | "error" | "incomplete" | "timeout");
        let mut seen = Vec::new();
        loop {
            tokio::select! {
                biased;
                msg = rx.recv() => {
                    let (headers, data, when) = msg.unwrap();
                    assert!(headers.get("authorization").is_some_and(|h| h == auth.as_str()));
                    seen.push((data, when));
                    assert!(seen.len() <= 2, "too many requests");
                    if mode == "timeout" {
                        tokio::time::pause();
                        tokio::time::advance(Duration::from_secs(90)).await;
                        tokio::time::resume();
                    }
                }
                next = socket.accept() => { next.unwrap(); break; }
            }
        }
        worker.abort();
        server.abort();
        assert_eq!(seen.len(), if retry || mode == "batch" {2} else {1});
        if retry {
            assert!(seen[0].0 == seen[1].0, "the retry changed the payload");
            assert!(seen[1].1 - seen[0].1 >= Duration::from_millis(1900));
        }
        let mut ids = HashSet::new();
        let mut notifications = HashSet::new();
        for (data, _) in seen.iter().take(if retry {1} else {seen.len()}) {
            let payload: Value = serde_json::from_slice(data).unwrap();
            let items = payload["items"].as_array().unwrap();
            assert!((1..=20).contains(&items.len()));
            if mode == "control" {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0]["phone_public_key"], PHONE);
                return;
            }
            assert_eq!(payload["version"], 2);
            for item in items {
                let plain = open_item(item);
                assert!(ids.insert(plain["message_id"].as_str().unwrap().to_owned()));
                let id = plain["notification_id"].as_str().unwrap();
                assert!(notifications.insert(id.to_owned()));
                if id == "n-1" {
                    assert_eq!(plain["title"], "需要批准");
                    assert_eq!(plain["body"], "Yu 正在等待");
                } else {
                    assert_eq!(plain["title"], "中".repeat(66));
                    assert!(!plain["body"].as_str().unwrap().is_empty());
                }
            }
        }
        let count = if mode == "batch" {21} else {1};
        assert_eq!(notifications, (1..=count).map(|i| format!("n-{i}")).collect());
    });
}

#[test]
fn f11_push_cloud_recipients_only() { isolated(|| exercise("control")); }

macro_rules! push_case {
    ($name:ident, $mode:literal) => {
        #[test]
        #[ignore = "F-11 pending authenticated sender"]
        fn $name() { isolated(|| exercise($mode)); }
    };
}
push_case!(f11_push_accepted, "accepted");
push_case!(f11_push_batches_and_limits, "batch");
push_case!(f11_push_forbidden, "denied");
push_case!(f11_push_update_needed, "version");
push_case!(f11_push_no_token, "rejected");
push_case!(f11_push_retry_503, "unavailable");
push_case!(f11_push_retry_502, "error");
push_case!(f11_push_retry_timeout, "timeout");
push_case!(f11_push_retry_missing_result, "incomplete");
