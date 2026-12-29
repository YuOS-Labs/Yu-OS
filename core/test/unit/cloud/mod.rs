use super::*;
use super::state::Channel;
use std::path::Path;
use std::{env, fs, process::Stdio, sync::Barrier, thread, time::Instant};

// M6 protocol §4.9: SHA-256 of 32 raw 0x02 bytes, before base64url encoding.
const QR_HASH: &str = "75877bb41d393b5fb8455ce60ecd8dda001d06316496b14dfa7f895656eeca4a";

/// Seconds the cloud module's clock runs ahead, to expire codes without waiting.
pub(super) static CLOCK_AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

mod push_v2 {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/cloud/push_v2.rs"));
}

pub(super) fn isolated(test: fn()) {
    let paths = [
        ("HOME", "home"), ("TMPDIR", "tmp"), ("PATH", "bin"),
        ("YUOS_USER_DATA_DIR", "data"), ("YUOSD_SOCKET", "absent.sock"),
        ("XDG_RUNTIME_DIR", "run"), ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "share"), ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache"),
    ];
    if let Some(root) = env::var_os("F1_STATE_ROOT").map(PathBuf::from) {
        assert_eq!(root.parent(), Some(Path::new("/tmp")));
        assert!(root.file_name().unwrap().to_str().unwrap().starts_with("yu-f1-"));
        assert_eq!(env::current_dir().unwrap(), root);
        for (var, sub) in paths {
            assert_eq!(PathBuf::from(env::var_os(var).unwrap()), root.join(sub));
        }
        assert_eq!(dir(), root.join("data/cloud"));
        assert!(!root.join("data").exists() && !root.join("absent.sock").exists());
        test();
        fs::write(root.join("passed"), []).unwrap();
        return;
    }

    let tmp = tempfile::Builder::new().prefix("yu-f1-").tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let current = thread::current();
    let name = current.name().unwrap();
    let mut cmd = std::process::Command::new(env::current_exe().unwrap());
    cmd.args(["--exact", name, "--include-ignored", "--nocapture", "--test-threads=1"])
        .env_clear().env("F1_STATE_ROOT", root).current_dir(root)
        .stdin(Stdio::null()).stdout(Stdio::null())
        .stderr(fs::File::create(root.join("errors")).unwrap());
    for (var, sub) in paths {
        cmd.env(var, root.join(sub));
    }
    let mut child = cmd.spawn().unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("{name} timed out");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success() && root.join("passed").is_file(),
        "{name} ({status}): {}", fs::read_to_string(root.join("errors")).unwrap()
    );
}

pub(super) fn read(file: &str) -> Value {
    let data = fs::read(dir().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_slice(&data).unwrap()
}

pub(super) fn seed(file: &str, data: &Value) {
    fs::create_dir_all(dir()).unwrap();
    fs::write(dir().join(file), serde_json::to_vec(data).unwrap()).unwrap();
}

pub(super) fn key(id: u8) -> String {
    URL_SAFE_NO_PAD.encode([id; 32])
}

pub(super) fn computer() -> Config {
    Config {
        server: "http://127.0.0.1:1".into(),
        name: "Test PC".into(),
        device_id: "fixture-pc".into(),
        device_secret: "test-only".into(),
        public_key: key(80),
        private_key: key(81),
    }
}

// Hold the claim poll open on loopback. The real QR writer has run by then,
// and the future is dropped before any claim or service command can run.
pub(super) fn cloud_issuer() -> impl Fn(u8) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let socket = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let mut pc = computer();
    pc.server = format!("http://{}", socket.local_addr().unwrap());
    save_config(&pc).unwrap();
    move |id| {
        let secret = [id; 32];
        rt.block_on(async {
            tokio::select! {
                result = authorize(&pc, "test-qr", &secret, true) => {
                    panic!("early exit: {result:?}")
                }
                accepted = socket.accept() => { accepted.unwrap(); }
            }
        });
    }
}

pub(super) fn connect(id: u8, secret: Option<u8>, source: Channel) -> bool {
    let payload = secret.map(|s| json!({"bind_secret": key(s)}).to_string()).unwrap_or_default();
    state::authorize_phone_key(&key(id), payload.as_bytes(), source).unwrap()
}

pub(super) fn relay(id: u8, secret: Option<u8>) -> bool {
    connect(id, secret, Channel::Cloud)
}

fn load_phones() -> Result<Vec<String>, String> {
    Ok(state::load_phones()?.into_iter().map(|phone| phone.public_key).collect())
}

fn load_pending() -> Result<Vec<Value>, String> {
    Ok(read("pending.json").as_array().unwrap().clone())
}

#[test]
fn f1_state_unknown_and_wrong_secret_leave_qr_available() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        let before = read("pending.json");
        assert!(!relay(10, None));
        assert!(!relay(10, Some(3)));
        assert!(load_phones().unwrap().is_empty());
        assert_eq!(read("pending.json"), before);
        assert!(relay(11, Some(2)));
        assert!(!relay(10, Some(2)));
    });
}

#[test]
fn f1_state_expired_qr_does_not_authorize() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        let mut pending = read("pending.json");
        pending[0]["expires_at"] = json!(now() - 1);
        seed("pending.json", &pending);
        assert!(!relay(10, Some(2)));
        assert!(load_phones().unwrap().is_empty());
    });
}

#[test]
fn f1_state_retry_after_consumption_keeps_one_phone() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        assert!(relay(10, Some(2)));
        let first = read("phones.json");
        assert!(load_pending().unwrap().is_empty());
        assert!(relay(10, Some(2)));
        assert!(relay(10, None));
        assert!(!relay(11, Some(2)));
        issue(3);
        assert!(relay(10, Some(3)));
        assert!(load_pending().unwrap().is_empty());
        assert!(!relay(11, Some(3)));
        assert_eq!(load_phones().unwrap(), [key(10)]);
        assert_eq!(read("phones.json"), first);
    });
}

#[test]
fn f1_state_two_phones_race_for_one_qr() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        let gate = &Barrier::new(2);
        let [a, b] = thread::scope(|s| {
            let workers = [10, 11].map(|id| {
                s.spawn(move || {
                    gate.wait();
                    relay(id, Some(2))
                })
            });
            workers.map(|worker| worker.join().unwrap())
        });
        assert_ne!(a, b);
        let (winner, other) = if a { (10, 11) } else { (11, 10) };
        assert_eq!(load_phones().unwrap(), [key(winner)]);
        assert!(load_pending().unwrap().is_empty());
        assert!(!relay(other, Some(2)));
        assert!(relay(winner, None));
    });
}

#[test]
fn f1_state_saves_v2_identity_and_cloud() {
    isolated(|| {
        let pc = computer();
        save_config(&pc).unwrap();
        assert_eq!(read("identity.json"), json!({
            "version": 2, "name": pc.name,
            "public_key": pc.public_key, "private_key": pc.private_key
        }));
        assert_eq!(read("cloud.json"), json!({
            "version": 2, "server": pc.server,
            "device_id": pc.device_id, "device_secret": pc.device_secret
        }));
        assert!(!dir().join("config.json").exists());
        assert_eq!(json!(load_config().unwrap().unwrap()), json!(pc));
    });
}

#[test]
fn f1_state_legacy_identity_is_not_migrated() {
    isolated(|| {
        seed("config.json", &json!({
            "name": "Old PC", "public_key": key(80), "private_key": key(81),
            "server": "http://127.0.0.1:1", "device_id": "old-pc", "device_secret": "fixture"
        }));
        assert!(load_config().unwrap().is_none());
        assert!(!dir().join("identity.json").exists() && !dir().join("cloud.json").exists());
    });
}

#[test]
fn f1_state_legacy_phone_list_is_not_an_authorization() {
    isolated(|| {
        seed("phones.json", &json!([key(10)]));
        assert!(!relay(10, None));
        assert!(load_phones().unwrap().is_empty());
    });
}

#[test]
fn f1_state_legacy_pending_does_not_authorize() {
    isolated(|| {
        seed("pending.json", &json!([{"secret":key(2),"expires_at":now()+600}]));
        assert!(!relay(10, Some(2)));
        assert!(load_phones().unwrap().is_empty());
    });
}

#[test]
fn f1_state_cloud_reissue_invalidates_old_qr() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        issue(3);
        assert!(!relay(10, Some(2)));
        assert!(relay(11, Some(3)));
        assert_eq!(load_phones().unwrap(), [key(11)]);
    });
}

#[test]
fn f1_state_cloud_qr_stores_digest_and_ten_minute_expiry() {
    isolated(|| {
        let issue = cloud_issuer();
        let start = now();
        issue(2);
        let pending = read("pending.json");
        let expiry = pending[0]["expires_at"].as_u64().unwrap();
        assert!((start + 600..=now() + 600).contains(&expiry));
        assert!(!pending.to_string().contains(&key(2)), "plaintext QR secret on disk");
        assert_eq!(pending, json!([{"via":"cloud","secret_sha256":QR_HASH,"expires_at":expiry}]));
    });
}

#[test]
fn f1_state_first_cloud_grant_records_channel_and_time() {
    isolated(|| {
        let issue = cloud_issuer();
        issue(2);
        let start = now();
        assert!(relay(10, Some(2)));
        let saved = read("phones.json");
        let added = saved["phones"][0]["added_at"].as_u64().expect("v2 added_at");
        assert!((start..=now()).contains(&added));
        assert_eq!(saved, json!({"version":2,"phones":[
            {"public_key":key(10),"via":["cloud"],"added_at":added}
        ]}));
    });
}

pub(super) fn phone(id: u8, via: &[&str]) -> Value {
    json!({"public_key":key(id),"via":via,"added_at":1700000000})
}

#[test]
fn f1_state_relay_requires_cloud_channel() {
    isolated(|| {
        save_config(&computer()).unwrap();
        let phones = json!({"version":2,"phones":[
            phone(10, &["direct"]), phone(11, &["cloud"]), phone(12, &["direct","cloud"])
        ]});
        seed("phones.json", &phones);
        assert!(!relay(10, None));
        assert!(relay(11, None));
        assert!(relay(12, None));
        assert_eq!(read("phones.json"), phones);
    });
}

#[test]
fn f1_state_direct_qr_survives_relay_attempts_and_cloud_pairing() {
    isolated(|| {
        let issue = cloud_issuer();
        let direct = json!({"via":"direct","secret_sha256":QR_HASH,"expires_at":now()+300});
        issue(3);
        let mut pending = read("pending.json");
        pending[0]["expires_at"] = json!(now() - 1);
        pending.as_array_mut().unwrap().push(direct.clone());
        seed("pending.json", &pending);
        assert!(!relay(10, None));
        assert!(!relay(10, Some(2)));
        assert!(!relay(10, Some(3)));
        assert!(!relay(10, Some(4)));
        assert!(load_phones().unwrap().is_empty());
        assert!(read("pending.json").as_array().unwrap().contains(&direct));
        issue(5);
        assert!(relay(11, Some(5)));
        assert_eq!(read("pending.json"), json!([direct]));
        assert!(!relay(10, None));
    });
}

#[test]
fn f1_state_merge_cloud_at_capacity_keeps_other_grants() {
    isolated(|| {
        let issue = cloud_issuer();
        let phones: Vec<_> = (10..26).map(|id| phone(id, &["direct"])).collect();
        seed("phones.json", &json!({"version":2,"phones":phones}));
        issue(2);
        assert!(relay(10, Some(2)));
        assert!(load_pending().unwrap().is_empty());
        assert!(relay(10, None));
        assert!(!relay(11, Some(2)));
        let saved = read("phones.json");
        assert_eq!(saved["version"], 2);
        let rows = saved["phones"].as_array().unwrap();
        assert_eq!(rows.len(), 16);
        assert!(phones[1..].iter().all(|other| rows.contains(other)));
        assert!(rows.contains(&phone(10, &["direct", "cloud"]))
            || rows.contains(&phone(10, &["cloud", "direct"])));
    });
}

#[test]
fn f1_state_seventeenth_phone_cannot_replace_existing_grants() {
    isolated(|| {
        let issue = cloud_issuer();
        for id in 10..26 {
            issue(id + 30);
            assert!(relay(id, Some(id + 30)));
        }
        assert_eq!(load_phones().unwrap().len(), 16);
        let before = read("phones.json");
        issue(2);
        assert!(!relay(26, Some(2)));
        assert_eq!(read("phones.json"), before);
        for id in 10..26 {
            assert!(relay(id, None));
        }
    });
}
