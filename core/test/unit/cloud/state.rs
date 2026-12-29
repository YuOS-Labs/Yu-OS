use super::*;
use crate::cloud::relay::{phone as serve_phone, revoked_message, stay_connected, Ctx};
use crate::cloud::tests::{
    cloud_issuer, computer, connect, isolated, key, phone, read, relay, seed, CLOCK_AHEAD,
};
use crate::cloud::{authorize, authorize_phone, pair, run};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

fn direct(id: u8, secret: Option<u8>) -> bool {
    connect(id, secret, Channel::Direct)
}

fn issue_direct(id: u8) {
    issue_direct_secret(&[id; 32]).unwrap();
}

fn issue_cloud(id: u8) -> u64 {
    let device_id = read(CLOUD)["device_id"].as_str().unwrap().to_string();
    issue_cloud_secret(&device_id, &[id; 32]).unwrap()
}

fn advance_clock(seconds: u64) {
    CLOCK_AHEAD.fetch_add(seconds, std::sync::atomic::Ordering::SeqCst);
}

fn via(id: u8) -> Value {
    let phones = read(PHONES);
    let phone = phones["phones"].as_array().unwrap().iter().find(|p| p["public_key"] == key(id));
    phone.map(|phone| phone["via"].clone()).unwrap_or(Value::Null)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

#[test]
fn f1_state_direct_pairing_works_without_a_cloud_binding() {
    isolated(|| {
        let start = now();
        issue_direct(2);
        let pending = read(PENDING);
        let expiry = pending[0]["expires_at"].as_u64().unwrap();
        assert!((start + 300..=now() + 300).contains(&expiry));
        assert_eq!(pending, json!([{
            "via": "direct", "expires_at": expiry,
            "secret_sha256": "75877bb41d393b5fb8455ce60ecd8dda001d06316496b14dfa7f895656eeca4a"
        }]));
        assert!(direct(10, Some(2)));
        assert_eq!(via(10), json!(["direct"]));
        assert_eq!(read(PENDING), json!([]));
        assert!(direct(10, Some(2)) && direct(10, None));
        assert!(!direct(11, Some(2)));
        assert!(!relay(10, None));
        assert!(!dir().join(CLOUD).exists());
        assert!(load_config().unwrap().is_none());
    });
}

#[test]
fn f1_state_direct_rejects_expired_and_malformed_secrets() {
    isolated(|| {
        issue_direct(2);
        for payload in ["", "{}", "null", r#"{"bind_secret":2}"#, r#"{"bind_secret":"AgI"}"#] {
            assert!(!authorize_phone_key(&key(10), payload.as_bytes(), Channel::Direct).unwrap());
        }
        let padded = json!({"bind_secret": format!("{}=", key(2))}).to_string();
        assert!(!authorize_phone_key(&key(10), padded.as_bytes(), Channel::Direct).unwrap());
        let mut pending = read(PENDING);
        assert_eq!(pending.as_array().unwrap().len(), 1);
        pending[0]["expires_at"] = json!(now());
        seed(PENDING, &pending);
        assert!(!direct(10, Some(2)));
        assert!(load_phones().unwrap().is_empty());
    });
}

#[test]
fn f1_state_cloud_secret_is_refused_and_kept_on_direct_connections() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        let before = read(PENDING);
        assert!(!direct(10, Some(2)));
        assert_eq!(read(PENDING), before);
        assert!(load_phones().unwrap().is_empty());
        assert!(relay(11, Some(2)));
        assert_eq!(via(11), json!(["cloud"]));
    });
}

#[test]
fn f1_state_cloud_phone_connects_directly_then_adds_direct() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        assert!(relay(10, Some(2)));
        let added = read(PHONES)["phones"][0]["added_at"].clone();
        // A stale direct code still connects, without adding the channel.
        assert!(direct(10, None) && direct(10, Some(3)));
        assert_eq!(via(10), json!(["cloud"]));
        issue_direct(3);
        assert!(relay(10, Some(3)));
        assert_eq!(via(10), json!(["cloud"]));
        assert!(direct(10, Some(3)));
        assert_eq!(read(PHONES), json!({"version": 2, "phones": [
            {"public_key": key(10), "via": ["direct", "cloud"], "added_at": added}
        ]}));
        assert_eq!(read(PENDING), json!([]));
        assert!(!direct(11, Some(3)));
    });
}

#[test]
fn f1_state_new_secret_replaces_only_its_own_channel() {
    isolated(|| {
        let issue = cloud_issuer();
        issue_direct(2);
        issue(3);
        issue_direct(4);
        assert_eq!(read(PENDING).as_array().unwrap().len(), 2);
        assert!(!direct(10, Some(2)));
        assert!(relay(10, Some(3)));
        issue(5);
        assert!(direct(11, Some(4)));
        assert!(relay(12, Some(5)));
    });
}

#[test]
fn f1_state_full_list_refuses_direct_but_extends_known_phones() {
    isolated(|| {
        let phones: Vec<_> = (10..26).map(|id| phone(id, &["cloud"])).collect();
        seed(PHONES, &json!({"version": 2, "phones": phones}));
        issue_direct(2);
        let before = read(PHONES);
        assert!(!direct(26, Some(2)));
        assert_eq!(read(PHONES), before);
        assert!(direct(25, Some(2)));
        assert_eq!(via(25), json!(["direct", "cloud"]));
        assert_eq!(load_phones().unwrap().len(), 16);
    });
}

#[test]
fn f1_state_removal_by_channel_drops_only_empty_phones() {
    isolated(|| {
        let phones = json!({"version": 2, "phones": [
            phone(10, &["direct"]), phone(11, &["cloud"]), phone(12, &["direct", "cloud"]),
            phone(13, &["direct", "cloud"])
        ]});
        seed(PHONES, &phones);
        assert!(!remove_phone(&key(10), Some(Channel::Cloud)).unwrap());
        assert!(!remove_phone(&key(99), None).unwrap());
        assert_eq!(read(PHONES), phones);
        assert!(remove_phone(&key(12), Some(Channel::Direct)).unwrap());
        assert_eq!(via(12), json!(["cloud"]));
        assert!(remove_phone(&key(13), None).unwrap());
        assert_eq!(via(13), Value::Null);

        save_config(&computer()).unwrap();
        issue_direct(2);
        issue_cloud(3);
        assert!(remove_channel(Channel::Direct).unwrap());
        assert!(!direct(10, None) && !direct(14, Some(2)));
        assert_eq!(cloud_phones().unwrap(), [key(11), key(12)]);
        assert!(relay(14, Some(3)));
        assert!(remove_channel(Channel::Cloud).unwrap());
        assert!(!remove_channel(Channel::Cloud).unwrap());
        assert!(load_phones().unwrap().is_empty());
    });
}

#[test]
fn f1_state_push_targets_only_cloud_phones() {
    isolated(|| {
        seed(PHONES, &json!({"version": 2, "phones": [
            phone(10, &["direct"]), phone(11, &["cloud"]), phone(12, &["direct", "cloud"])
        ]}));
        assert_eq!(cloud_phones().unwrap(), [key(11), key(12)]);
    });
}

#[test]
fn f1_state_identity_is_created_once_and_binding_never_replaced() {
    isolated(|| {
        assert!(load_config().unwrap().is_none() && !exists().unwrap());
        assert!(!dir().exists(), "reading must not create state");
        let first = ensure_identity(Some("Studio")).unwrap();
        assert_eq!(unb64(&first.private_key).unwrap().len(), 32);
        assert_eq!(ensure_identity(None).unwrap().name, "Studio");
        let renamed = ensure_identity(Some("Desk")).unwrap();
        assert_eq!(renamed.name, "Desk");
        assert_eq!(renamed.private_key, first.private_key);

        let mut config = computer();
        assert!(save_config(&config).is_err(), "another identity");
        assert!(!dir().join(CLOUD).exists());
        config.public_key = first.public_key;
        config.private_key = first.private_key;
        save_config(&config).unwrap();
        let bound = read(CLOUD);
        config.device_id = "other".into();
        assert!(save_config(&config).is_err(), "another binding");
        assert_eq!(read(CLOUD), bound);
    });
}

#[test]
fn f1_state_legacy_files_do_not_block_pairing() {
    isolated(|| {
        seed(LEGACY_CONFIG, &json!({"device_id": "old", "private_key": key(81)}));
        seed(PHONES, &json!([key(10)]));
        seed(PENDING, &json!([{"secret": key(2), "expires_at": now() + 600}]));
        issue_direct(3);
        assert!(direct(11, Some(3)));
        assert!(!direct(10, None) && !direct(10, Some(2)));
        save_config(&computer()).unwrap();
        assert_eq!(load_config().unwrap().unwrap().device_id, "fixture-pc");
        assert_eq!(load_phones().unwrap().len(), 1);
    });
}

#[test]
fn f1_state_files_are_private_and_errors_hide_contents() {
    isolated(|| {
        save_config(&computer()).unwrap();
        issue_direct(2);
        assert!(direct(10, Some(2)));
        let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir()), 0o700);
        for entry in fs::read_dir(dir()).unwrap() {
            let path = entry.unwrap().path();
            assert_eq!(mode(path.clone()), 0o600, "{}", path.display());
        }
        seed(IDENTITY, &json!({"version": 2, "name": "x", "public_key": "x", "private_key": ["hidden"]}));
        let error = load_config().err().unwrap();
        assert!(error.contains("invalid contents") && !error.contains("hidden"), "{error}");
        seed(IDENTITY, &json!({"version": 3}));
        assert!(ensure_identity(None).is_err(), "a newer identity must not be overwritten");
        assert_eq!(read(IDENTITY), json!({"version": 3}));
    });
}

#[test]
fn f1_state_clear_all_keeps_the_lock() {
    isolated(|| {
        use std::os::unix::fs::MetadataExt;
        seed(LEGACY_CONFIG, &json!({}));
        save_config(&computer()).unwrap();
        issue_direct(2);
        assert!(direct(10, Some(2)));
        issue_direct(3);
        fs::write(dir().join("identity.tmp"), "partial").unwrap();
        let lock = || fs::metadata(dir().join("state.lock")).unwrap().ino();
        let before = lock();
        assert!(exists().unwrap());
        clear_all().unwrap();
        assert!(!exists().unwrap());
        assert_eq!(lock(), before);
        for entry in fs::read_dir(dir()).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(name.ends_with(".lock"), "{name} is left");
        }
        clear_all().unwrap();
        assert_eq!(run("unpair", &[]).unwrap(), json!({"status": "not_bound"}));
    });
}

#[test]
fn f1_state_progress_tells_use_from_replacement_and_unbinding() {
    isolated(|| {
        save_config(&computer()).unwrap();
        let progress = |id: u8, expires_at| cloud_progress("fixture-pc", &[id; 32], expires_at);
        let expires_at = issue_cloud(2);
        assert_eq!(progress(2, expires_at).unwrap(), Progress::Waiting);
        issue_direct(4);
        assert_eq!(progress(2, expires_at).unwrap(), Progress::Waiting);
        issue_cloud(3);
        assert!(progress(2, expires_at).unwrap_err().contains("newer QR code"));
        assert_eq!(progress(2, now()).unwrap(), Progress::Waiting);
        assert!(relay(10, Some(3)));
        assert_eq!(progress(3, expires_at).unwrap(), Progress::Authorized);
        assert!(progress(2, expires_at).unwrap_err().contains("newer QR code"), "used by 3, not 2");
        remove_phone(&key(10), None).unwrap();
        assert!(progress(3, expires_at).unwrap_err().contains("removed"));
        assert!(unbind_cloud("fixture-pc").unwrap());
        assert!(progress(3, expires_at).unwrap_err().contains("no longer bound"));
    });
}

#[test]
fn f1_state_failed_pairing_keeps_a_binding_in_use() {
    isolated(|| {
        save_config(&computer()).unwrap();
        issue_cloud(2);
        assert!(!abandon_cloud_pairing("other", &[2; 32]).unwrap());
        assert!(!abandon_cloud_pairing("fixture-pc", &[3; 32]).unwrap(), "a newer code is waiting");
        assert!(relay(10, Some(2)));
        assert!(!abandon_cloud_pairing("fixture-pc", &[2; 32]).unwrap(), "a phone is authorized");
        assert!(dir().join(CLOUD).exists());
    });
}

/// Answers on loopback in place of the Yu cloud. `reply` maps method, path and
/// body to a status and JSON body.
async fn cloud_stand_in(
    reply: impl Fn(&str, &str, Value) -> (u16, Value) + Send + Sync + 'static,
) -> String {
    let reply = Arc::new(reply);
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let reply = reply.clone();
        async move {
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, 65536).await.unwrap();
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (status, body) = reply(parts.method.as_str(), parts.uri.path(), body);
            (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(body))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn pair_with(outcome: (u16, Value)) -> (Result<Value, String>, Value) {
    let sent = Arc::new(Mutex::new(Value::Null));
    let seen = sent.clone();
    let result = runtime().block_on(async move {
        let server = cloud_stand_in(move |method, path, body| match (method, path) {
            ("POST", "/v1/pairings") => {
                *seen.lock().unwrap() = body;
                (200, json!({"device_id": "D1", "device_secret": "fixture", "pairing_id": "P1"}))
            }
            ("GET", "/v1/pairings/P1") => {
                // The cloud's hash and the local digest cover the same secret.
                let hash = seen.lock().unwrap()["bind_secret_hash"].as_str().unwrap().to_string();
                let pending = read(PENDING);
                let cloud = pending.as_array().unwrap().iter().find(|e| e["via"] == "cloud").unwrap();
                assert_eq!(cloud["secret_sha256"], hex::encode(unb64(&hash).unwrap()));
                assert_eq!(read(CLOUD)["device_id"], "D1");
                if outcome.1["claimed"] == true {
                    advance_clock(600);
                }
                outcome.clone()
            }
            other => panic!("unexpected request {other:?}"),
        })
        .await;
        pair(&["--json-events".into(), "--server".into(), server]).await
    });
    let sent = sent.lock().unwrap().clone();
    (result, sent)
}

#[test]
fn f1_state_expired_or_failed_cloud_pairing_keeps_identity_and_direct() {
    isolated(|| {
        let identity = ensure_identity(Some("Studio")).unwrap();
        issue_direct(2);
        assert!(direct(10, Some(2)));
        issue_direct(4);
        let (saved, phones, pending) = (read(IDENTITY), read(PHONES), read(PENDING));
        // Outlives the clock change below; its own expiry is tested elsewhere.
        let mut pending = pending;
        pending[0]["expires_at"] = json!(now() + 3600);
        seed(PENDING, &pending);
        for (outcome, message) in [
            ((200, json!({"claimed": false, "expired": true})), "pairing expired"),
            ((500, json!({"error": "fixture"})), "fixture"),
            // Claimed, but the phone never completes the handshake.
            ((200, json!({"claimed": true})), "pairing expired"),
        ] {
            let claimed = outcome.1["claimed"] == true;
            let (result, sent) = pair_with(outcome);
            assert_eq!(CLOCK_AHEAD.load(std::sync::atomic::Ordering::SeqCst) > 0, claimed);
            assert!(result.unwrap_err().contains(message));
            assert_eq!(sent["pc_public_key"], identity.public_key);
            assert_eq!(sent["name"], "Studio");
            assert!(!dir().join(CLOUD).exists());
            assert_eq!((read(IDENTITY), read(PHONES), read(PENDING)),
                (saved.clone(), phones.clone(), pending.clone()));
        }
        assert!(direct(10, None) && direct(11, Some(4)));
    });
}

#[test]
fn f1_state_replaced_qr_ends_the_older_command() {
    isolated(|| {
        let mut pc = computer();
        runtime().block_on(async {
            pc.server = cloud_stand_in(|_, _, _| {
                issue_cloud(3);
                (200, json!({"claimed": false, "expired": false}))
            })
            .await;
            save_config(&pc).unwrap();
            let error = authorize(&pc, "P1", &[2; 32], true).await.unwrap_err();
            assert!(error.contains("newer QR code"), "{error}");
        });
        assert!(relay(10, Some(3)));
    });
}

#[test]
fn f1_state_qr_used_before_the_claim_is_seen_reports_authorized() {
    isolated(|| {
        let mut pc = computer();
        runtime().block_on(async {
            pc.server = cloud_stand_in(|_, _, _| {
                assert!(relay(10, Some(2)));
                // The command looks only after the code's lifetime.
                advance_clock(601);
                (200, json!({"claimed": true}))
            })
            .await;
            save_config(&pc).unwrap();
            let result = authorize(&pc, "P1", &[2; 32], true).await.unwrap();
            assert_eq!(result["status"], "authorized");
        });
    });
}

#[test]
fn f1_state_replaced_qr_is_not_authorized_by_the_newer_one() {
    isolated(|| {
        let mut pc = computer();
        runtime().block_on(async {
            // The newer code is issued and used before the older command looks.
            pc.server = cloud_stand_in(|_, _, _| {
                issue_cloud(3);
                assert!(relay(10, Some(3)));
                (200, json!({"claimed": true}))
            })
            .await;
            save_config(&pc).unwrap();
            let error = authorize(&pc, "P1", &[2; 32], true).await.unwrap_err();
            assert!(error.contains("newer QR code"), "{error}");
        });
        assert_eq!(cloud_phones().unwrap(), [key(10)]);
    });
}

#[test]
fn f1_state_late_issue_response_leaves_the_new_binding_alone() {
    isolated(|| {
        runtime().block_on(async {
            let mut old = computer();
            old.device_id = "D1".into();
            // D1 is replaced by D2, with its own code, while the server answers.
            old.server = cloud_stand_in(|method, path, _| {
                assert_eq!((method, path), ("POST", "/v1/devices/D1/pairings"));
                assert!(unbind_cloud("D1").unwrap());
                let mut new = computer();
                new.device_id = "D2".into();
                save_config(&new).unwrap();
                issue_cloud(3);
                (200, json!({"pairing_id": "P1"}))
            })
            .await;
            save_config(&old).unwrap();
            let error = authorize_phone(&["--json-events".into()]).await.unwrap_err();
            assert!(error.contains("binding changed"), "{error}");
        });
        assert_eq!(read(PENDING).as_array().unwrap().len(), 1);
        assert_eq!(cloud_progress("D2", &[3; 32], now() + 600).unwrap(), Progress::Waiting);
        assert!(relay(10, Some(3)));
    });
}

/// Makes writing `file` fail until the returned directory is removed.
fn block_writes(file: &str) -> PathBuf {
    let obstacle = dir().join(file).with_extension("tmp");
    fs::create_dir(&obstacle).unwrap();
    obstacle
}

#[test]
fn f1_state_failed_writes_never_split_use_and_authorization() {
    isolated(|| {
        save_config(&computer()).unwrap();
        issue_cloud(9);
        assert!(relay(30, Some(9)), "another authorized phone");
        let use_code = |id: u8, secret: u8| {
            let payload = json!({"bind_secret": key(secret)}).to_string();
            authorize_phone_key(&key(id), payload.as_bytes(), Channel::Cloud)
        };
        for (round, file) in [USED, PHONES, PENDING].into_iter().enumerate() {
            let (first, second, secret) = (10 + round as u8, 20 + round as u8, 2 + round as u8);
            let expires_at = issue_cloud(secret);
            let progress = || cloud_progress("fixture-pc", &[secret; 32], expires_at);
            let phones = read(PHONES);
            let obstacle = block_writes(file);
            assert!(use_code(first, secret).is_err(), "{file}");
            if file == USED {
                // Nothing was decided: the code is still free.
                assert_eq!(progress().unwrap(), Progress::Waiting);
                assert_eq!(read(PHONES), phones);
            } else {
                assert!(use_code(second, secret).is_err(), "{file}");
                assert!(progress().is_err(), "{file}");
            }
            fs::remove_dir(obstacle).unwrap();
            if file != USED {
                assert!(!use_code(second, secret).unwrap(), "{file}: decided for the first phone");
            }
            assert!(use_code(first, secret).unwrap(), "{file}");
            assert!(!use_code(second, secret).unwrap(), "{file}");
            assert_eq!(progress().unwrap(), Progress::Authorized);
            assert_eq!(read(PENDING), json!([]));
            assert_eq!(load_phones().unwrap().len(), 2 + round);
        }
        // A completed use is not applied again.
        assert!(remove_phone(&key(12), None).unwrap());
        assert!(!relay(12, Some(4)));
        assert_eq!(load_phones().unwrap().len(), 3);
        assert!(!fs::read_to_string(dir().join(USED)).unwrap().contains(&key(4)));
    });
}

#[test]
fn f1_state_unfinished_use_is_dropped_by_a_full_reset() {
    isolated(|| {
        save_config(&computer()).unwrap();
        issue_direct(2);
        let obstacle = block_writes(PHONES);
        let payload = json!({"bind_secret": key(2)}).to_string();
        assert!(authorize_phone_key(&key(10), payload.as_bytes(), Channel::Direct).is_err());
        assert_eq!(read(USED)[0]["applied"], false);
        fs::remove_dir(obstacle).unwrap();
        clear_all().unwrap();
        assert!(!exists().unwrap());
        assert!(!direct(10, Some(2)));
    });
}

#[test]
fn f1_state_only_a_real_unbinding_asks_to_pair_again() {
    assert!(revoked_message(true).contains("yu cloud pair"));
    let late = revoked_message(false);
    assert!(!late.contains("pair") && !late.contains("unbound"));
}

fn context(config: Config) -> Arc<Ctx> {
    Arc::new(Ctx::new(config, axum::Router::new(), 0, None).unwrap())
}

#[test]
fn f1_state_relay_401_removes_only_the_rejected_binding() {
    isolated(|| {
        let phones = json!({"version": 2, "phones": [
            phone(10, &["direct"]), phone(11, &["cloud"]), phone(12, &["direct", "cloud"])
        ]});
        runtime().block_on(async {
            let mut old = computer();
            old.device_id = "D1".into();
            old.server = cloud_stand_in(|_, path, _| {
                assert_eq!(path, "/v1/relay/device");
                (401, Value::Null)
            })
            .await;
            save_config(&old).unwrap();
            seed(PHONES, &phones);
            issue_direct(2);
            issue_cloud(3);
            let identity = read(IDENTITY);
            let unbound = json!({"status": "unbound"});
            assert_eq!(stay_connected(&context(old.clone())).await.unwrap(), unbound);
            assert!(!dir().join(CLOUD).exists());
            assert_eq!(read(IDENTITY), identity);
            assert_eq!(read(PHONES), json!({"version": 2, "phones": [
                phone(10, &["direct"]), phone(12, &["direct"])
            ]}));
            assert_eq!(read(PENDING).as_array().unwrap().len(), 1);
            assert!(direct(12, None) && !relay(12, None) && direct(13, Some(2)));

            // The computer is bound as D2 before D1's rejection arrives.
            let mut new = old.clone();
            new.device_id = "D2".into();
            save_config(&new).unwrap();
            seed(PHONES, &phones);
            issue_cloud(4);
            let before = (read(CLOUD), read(PHONES), read(PENDING), read(IDENTITY));
            assert_eq!(stay_connected(&context(old)).await.unwrap(), unbound);
            assert_eq!((read(CLOUD), read(PHONES), read(PENDING), read(IDENTITY)), before);
            assert!(relay(11, None));
        });
    });
}

/// Runs a phone's side of the real handshake. `Err` is the close reason.
async fn shake(ctx: &Arc<Ctx>, private: &[u8], computer: &[u8], source: Channel, secret: Option<u8>) -> Result<(), String> {
    let mut noise = snow::Builder::new(noise_params(NOISE_IK))
        .local_private_key(private)
        .and_then(|builder| builder.remote_public_key(computer))
        .and_then(|builder| builder.build_initiator())
        .unwrap();
    let payload = secret.map(|s| json!({"bind_secret": key(s)}).to_string()).unwrap_or_default();
    let mut buffer = vec![0u8; 65535];
    let len = noise.write_message(payload.as_bytes(), &mut buffer).unwrap();
    let (incoming, rx) = mpsc::channel(4);
    let (tx, mut outgoing) = mpsc::channel(4);
    incoming.send(buffer[..len].to_vec()).await.unwrap();
    let channel = (source == Channel::Cloud).then_some(7);
    tokio::spawn(serve_phone(ctx.clone(), channel, rx, tx));
    match outgoing.recv().await.unwrap() {
        Message::Close(frame) => {
            let frame = frame.unwrap();
            assert_eq!(u16::from(frame.code), 4403);
            Err(frame.reason.to_string())
        }
        Message::Binary(data) => {
            let data = if source == Channel::Cloud {
                assert_eq!(data[..4], 7u32.to_be_bytes());
                if data[4] == 3 {
                    return Err(String::from_utf8(data[5..].to_vec()).unwrap());
                }
                data[5..].to_vec()
            } else {
                data.to_vec()
            };
            noise.read_message(&data, &mut buffer).unwrap();
            assert!(noise.is_handshake_finished());
            Ok(())
        }
        other => panic!("unexpected message {other:?}"),
    }
}

#[test]
fn f1_state_real_handshakes_pass_their_own_channel() {
    isolated(|| {
        runtime().block_on(async {
            let identity = ensure_identity(None).unwrap();
            let mut config = computer();
            config.public_key = identity.public_key.clone();
            config.private_key = identity.private_key.clone();
            save_config(&config).unwrap();
            let ctx = context(config);
            let computer = unb64(&identity.public_key).unwrap();
            let keypair = || snow::Builder::new(noise_params(NOISE_IK)).generate_keypair().unwrap();
            let (a, b) = (keypair(), keypair());
            let refused = Err("phone_authorization_required".to_string());
            use Channel::{Cloud, Direct};

            issue_direct(2);
            issue_cloud(3);
            let pending = read(PENDING);
            assert_eq!(shake(&ctx, &a.private, &computer, Cloud, Some(2)).await, refused);
            assert_eq!(shake(&ctx, &a.private, &computer, Direct, Some(3)).await, refused);
            assert_eq!(read(PENDING), pending);
            shake(&ctx, &a.private, &computer, Direct, Some(2)).await.unwrap();
            assert_eq!(shake(&ctx, &a.private, &computer, Cloud, None).await, refused);
            shake(&ctx, &b.private, &computer, Cloud, Some(3)).await.unwrap();
            shake(&ctx, &b.private, &computer, Direct, None).await.unwrap();
            let phones = load_phones().unwrap();
            assert_eq!(phones.len(), 2);
            assert!(phones[0].public_key == b64(&a.public) && phones[0].via == [Direct]);
            assert!(phones[1].public_key == b64(&b.public) && phones[1].via == [Cloud]);
        });
    });
}

fn wait_for(path: &Path) -> String {
    let start = Instant::now();
    loop {
        match fs::read_to_string(path) {
            Ok(text) if !text.is_empty() => return text,
            _ if start.elapsed() > Duration::from_secs(6) => panic!("no {}", path.display()),
            _ => thread::yield_now(),
        }
    }
}

/// Two child processes of this test compete, a fresh secret and two fresh
/// phones per round.
#[test]
fn f1_state_two_processes_race_for_one_qr() {
    const ROUNDS: u8 = 12;
    if let Some(base) = env::var_os("F1_STATE_RACER") {
        let base: u8 = base.to_str().unwrap().parse().unwrap();
        let root = PathBuf::from(env::var_os("F1_STATE_ROOT").unwrap());
        assert_eq!(dir(), root.join("data/cloud"));
        fs::write(root.join(format!("ready-{base}")), "1").unwrap();
        for round in 0..ROUNDS {
            wait_for(&root.join(format!("go-{round}")));
            let won = direct(base + round, Some(200 + round));
            fs::write(root.join(format!("won-{base}-{round}")), won.to_string()).unwrap();
        }
        return;
    }
    isolated(|| {
        let root = PathBuf::from(env::var_os("F1_STATE_ROOT").unwrap());
        let name = thread::current().name().unwrap().to_string();
        let mut racers = [100u8, 150].map(|base| {
            std::process::Command::new(env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture", "--test-threads=1"])
                .env("F1_STATE_RACER", base.to_string())
                .spawn()
                .unwrap()
        });
        assert_ne!(racers[0].id(), racers[1].id());
        for base in [100, 150] {
            wait_for(&root.join(format!("ready-{base}")));
        }
        for round in 0..ROUNDS {
            issue_direct(200 + round);
            fs::write(root.join(format!("go-{round}")), "1").unwrap();
            let [a, b] = [100, 150]
                .map(|base| wait_for(&root.join(format!("won-{base}-{round}"))) == "true");
            assert_ne!(a, b, "round {round}");
            let winner = if a { 100 } else { 150 } + round;
            let phones = load_phones().unwrap();
            assert_eq!(phones.len(), usize::from(round) + 1);
            assert_eq!(phones.last().unwrap().public_key, key(winner));
            assert_eq!(read(PENDING), json!([]));
        }
        for racer in &mut racers {
            assert!(racer.wait().unwrap().success());
        }
    });
}
