//! `yu cloud`: bind this computer to a Yu account so the owner's phones can
//! reach the agent API through the end-to-end encrypted yuos-cloud relay.

mod push;
mod relay;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::yuosd::routes::Command;

/// Set by release builds; other builds pass `--server`.
const DEFAULT_SERVER: Option<&str> = option_env!("YUOS_CLOUD_SERVER");
const SERVICE: &str = "yuos-cloud.service";
const PAIRING_TTL_SECS: u64 = 600;
const NOISE_IK: &str = "Noise_IK_25519_ChaChaPoly_SHA256";

#[derive(Clone, Serialize, Deserialize)]
struct Config {
    server: String,
    name: String,
    device_id: String,
    device_secret: String,
    public_key: String,
    private_key: String,
}

impl Config {
    fn authorization(&self) -> String {
        format!("Device {}:{}", self.device_id, self.device_secret)
    }
}

#[derive(Serialize, Deserialize)]
struct PendingSecret {
    secret: String,
    expires_at: u64,
}

pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("tokio runtime: {error}"))?;
    match command {
        "pair" => runtime.block_on(pair(args)),
        "authorize-phone" => runtime.block_on(authorize_phone(args)),
        "status" => runtime.block_on(status()),
        "remove-approval" => runtime.block_on(remove_approval(args)),
        "unpair" => runtime.block_on(unpair()),
        "run" => runtime.block_on(run_connector()),
        other => Err(format!(
            "unknown cloud command: {other} (pair, authorize-phone, status, remove-approval, unpair, run)"
        )),
    }
}

/// The per-user service: idle while this computer is unbound, then keeps it
/// on the relay. Binding is picked up within seconds.
async fn run_connector() -> Result<Value, String> {
    crate::i18n::follow_system_language();
    loop {
        match load_config()? {
            Some(config) => {
                relay::run(config).await?;
            }
            None => tokio::time::sleep(Duration::from_secs(2)).await,
        }
    }
}

async fn pair(args: &[String]) -> Result<Value, String> {
    let mut server = DEFAULT_SERVER.map(String::from);
    let mut name = crate::sysinfo::hostname();
    let mut json_events = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json-events" => {
                json_events = true;
                i += 1;
            }
            "--server" => {
                let value = args.get(i + 1).ok_or_else(|| format!("{} needs a value", args[i]))?;
                server = Some(value.trim_end_matches('/').to_string());
                i += 2;
            }
            "--name" => {
                let value = args.get(i + 1).ok_or_else(|| format!("{} needs a value", args[i]))?;
                name = value.clone();
                i += 2;
            }
            other => return Err(format!("unknown flag for `pair`: {other}")),
        }
    }
    let server = server.ok_or("this build has no Yu cloud server; pass --server URL")?;
    if load_config()?.is_some() {
        return Err(
            "this computer is already bound; use `yu cloud authorize-phone` to add a phone or `yu cloud unpair` first"
                .into(),
        );
    }

    let keypair = snow::Builder::new(noise_params(NOISE_IK))
        .generate_keypair()
        .map_err(|error| format!("generate key: {error}"))?;
    let secret = random_secret()?;
    let created: Value = send(
        reqwest::Client::new()
            .post(format!("{server}/v1/pairings"))
            .json(&json!({
                "name": name,
                "pc_public_key": b64(&keypair.public),
                "bind_secret_hash": b64(&Sha256::digest(secret)),
            })),
    )
    .await?;
    let field = |key: &str| {
        created[key]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("server response is missing {key}"))
    };
    let config = Config {
        server,
        name,
        device_id: field("device_id")?,
        device_secret: field("device_secret")?,
        public_key: b64(&keypair.public),
        private_key: b64(&keypair.private),
    };
    save_config(&config)?;
    let result = authorize(&config, &field("pairing_id")?, &secret, json_events).await;
    if matches!(result, Err(ref error) if error.contains("expired")) {
        let _ = std::fs::remove_dir_all(dir());
    }
    result
}

async fn authorize_phone(args: &[String]) -> Result<Value, String> {
    let json_events = match args {
        [] => false,
        [arg] if arg == "--json-events" => true,
        _ => return Err("usage: yu cloud authorize-phone [--json-events]".into()),
    };
    let config = load_config()?.ok_or("this computer is not bound; run `yu cloud pair`")?;
    let secret = random_secret()?;
    let created: Value = send(
        reqwest::Client::new()
            .post(format!("{}/v1/devices/{}/pairings", config.server, config.device_id))
            .header("authorization", config.authorization())
            .json(&json!({ "bind_secret_hash": b64(&Sha256::digest(secret)) })),
    )
    .await?;
    let pairing_id = created["pairing_id"].as_str().ok_or("server response is missing pairing_id")?;
    authorize(&config, pairing_id, &secret, json_events).await
}

/// Shows the QR, waits for the account to claim it, starts the connector and
/// waits until the phone completes the encrypted handshake.
async fn authorize(
    config: &Config,
    pairing_id: &str,
    secret: &[u8; 32],
    json_events: bool,
) -> Result<Value, String> {
    let expires_at = now() + PAIRING_TTL_SECS;
    let encoded = b64(secret);
    update_pending(|pending| {
        pending.push(PendingSecret { secret: encoded.clone(), expires_at });
    })?;
    let uri = format!("yuos://bind?p={pairing_id}&k={}&t={encoded}", config.public_key);
    if json_events {
        println!("{}", json!({ "event": "pairing_qr", "uri": uri }));
    } else {
        let code = qrcode::QrCode::new(uri.as_bytes()).map_err(|error| format!("QR: {error}"))?;
        eprintln!(
            "\nScan with the Yu app (Computers → Add computer):\n\n{}\n\n{uri}\n",
            code.render::<qrcode::render::unicode::Dense1x2>()
                .quiet_zone(true)
                .build()
        );
    }

    let client = reqwest::Client::new();
    loop {
        let status: Value = send(
            client
                .get(format!("{}/v1/pairings/{pairing_id}", config.server))
                .header("authorization", config.authorization()),
        )
        .await?;
        if status["claimed"].as_bool() == Some(true) {
            break;
        }
        if status["expired"].as_bool() == Some(true) || now() >= expires_at {
            return Err("pairing expired; run the command again".into());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if json_events {
        println!("{}", json!({ "event": "pairing_claimed" }));
    } else {
        eprintln!("Claimed. Waiting for the phone to connect…");
    }
    // Lingering starts this user's services at boot, so the computer stays
    // on the relay with nobody signed in.
    let uid = unsafe { libc::getuid() }.to_string();
    if let Err(error) = command("loginctl", &["--no-ask-password", "enable-linger", &uid]) {
        eprintln!("yu cloud: enable-linger: {error}; the computer connects only while you are signed in");
    }
    let _ = command("systemctl", &["--user", "start", SERVICE]);

    let mut status = "claimed";
    while now() < expires_at {
        if !load_pending()?.iter().any(|entry| entry.secret == encoded) {
            status = "authorized";
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(json!({
        "status": status,
        "name": config.name,
        "device_id": config.device_id,
    }))
}

/// Phones allowed to approve requests; they need no cloud binding.
async fn approvals() -> Result<Value, String> {
    let list = push::rpc(Command::PhoneApprovalList, json!({})).await?;
    Ok(list["phones"].clone())
}

async fn remove_approval(args: &[String]) -> Result<Value, String> {
    let [id] = args else {
        return Err("usage: yu cloud remove-approval <id>".into());
    };
    push::rpc(Command::PhoneApprovalRemove, json!({ "id": id })).await
}

async fn status() -> Result<Value, String> {
    let approvals = approvals().await.unwrap_or_else(|_| json!([]));
    let Some(config) = load_config()? else {
        return Ok(json!({ "bound": false, "approvals": approvals }));
    };
    let phones: Vec<String> = load_phones()?
        .iter()
        .map(|key| hex::encode(&Sha256::digest(key.as_bytes())[..6]))
        .collect();
    Ok(json!({
        "bound": true,
        "server": config.server,
        "name": config.name,
        "device_id": config.device_id,
        "phones": phones,
        "approvals": approvals,
        "service": command("systemctl", &["--user", "is-active", SERVICE]).unwrap_or_else(|error| error),
    }))
}

async fn unpair() -> Result<Value, String> {
    let Some(config) = load_config()? else {
        return Ok(json!({ "status": "not_bound" }));
    };
    let response = reqwest::Client::new()
        .delete(format!("{}/v1/devices/me", config.server))
        .header("authorization", config.authorization())
        .send()
        .await
        .map_err(|error| format!("reach {}: {error}", config.server))?;
    if !response.status().is_success() && response.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Err(format!("server refused unbind: {}", response.status()));
    }
    for phone in approvals().await?.as_array().into_iter().flatten() {
        push::rpc(Command::PhoneApprovalRemove, json!({ "id": phone["id"] })).await?;
    }
    std::fs::remove_dir_all(dir()).map_err(|error| format!("remove {}: {error}", dir().display()))?;
    Ok(json!({ "status": "unbound" }))
}

/// Runs a systemd tool, reaching this user's manager even from a shell
/// without `XDG_RUNTIME_DIR` (e.g. `su` or SSH without a login session).
fn command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{}", unsafe { libc::getuid() }));
    }
    let out = command.output().map_err(|error| format!("{program}: {error}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else if stdout.is_empty() {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    } else {
        Err(stdout)
    }
}

/// Accepts a phone key already in `phones.json`, or a new one presenting a
/// pending bind secret in its handshake payload.
fn authorize_phone_key(phone: &str, payload: &[u8]) -> Result<bool, String> {
    let secret = serde_json::from_slice::<Value>(payload)
        .ok()
        .and_then(|value| value["bind_secret"].as_str().map(String::from));
    let mut consumed = false;
    if let Some(secret) = secret {
        update_pending(|pending| {
            let before = pending.len();
            pending.retain(|entry| entry.secret != secret);
            consumed = pending.len() != before;
        })?;
    }
    let mut known = false;
    update_json(&dir().join("phones.json"), |phones: &mut Vec<String>| {
        known = phones.iter().any(|key| key == phone);
        if !known && consumed {
            phones.push(phone.to_string());
        }
    })?;
    Ok(known || consumed)
}

fn load_phones() -> Result<Vec<String>, String> {
    read_json(&dir().join("phones.json")).map(Option::unwrap_or_default)
}

fn load_pending() -> Result<Vec<PendingSecret>, String> {
    read_json(&dir().join("pending.json")).map(Option::unwrap_or_default)
}

fn update_pending(change: impl FnOnce(&mut Vec<PendingSecret>)) -> Result<(), String> {
    update_json(&dir().join("pending.json"), |pending: &mut Vec<PendingSecret>| {
        let now = now();
        pending.retain(|entry| entry.expires_at > now);
        change(pending);
    })
}

/// Per-user, independent of an App's `YUOS_DATA_DIR`, so the CLI started from
/// any context and the user service share one binding.
fn dir() -> PathBuf {
    crate::paths::user_data_dir().join("cloud")
}

fn load_config() -> Result<Option<Config>, String> {
    read_json(&dir().join("config.json"))
}

fn save_config(config: &Config) -> Result<(), String> {
    update_json(&dir().join("config.json"), |slot: &mut Option<Config>| {
        *slot = Some(config.clone());
    })
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match crate::filelock::read_locked(path)? {
        Some(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| format!("{}: {error}", path.display())),
        None => Ok(None),
    }
}

fn update_json<T>(path: &Path, change: impl FnOnce(&mut T)) -> Result<(), String>
where
    T: serde::de::DeserializeOwned + Serialize + Default,
{
    crate::storage::ensure_private_dir(&dir())
        .map_err(|error| format!("secure {}: {error}", dir().display()))?;
    crate::filelock::update_locked(path, |old| {
        let mut value: T = match old {
            Some(text) => serde_json::from_str(&text).map_err(|error| error.to_string())?,
            None => T::default(),
        };
        change(&mut value);
        serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
    })
    .map_err(|error| format!("{}: {error}", path.display()))
}

async fn send(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = request.send().await.map_err(|error| format!("reach Yu cloud: {error}"))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        Ok(body)
    } else {
        Err(format!(
            "Yu cloud returned {status}: {}",
            body["error"].as_str().unwrap_or("request failed")
        ))
    }
}

fn noise_params(name: &str) -> snow::params::NoiseParams {
    name.parse().expect("valid Noise protocol name")
}

fn random_secret() -> Result<[u8; 32], String> {
    let mut secret = [0u8; 32];
    crate::credential::os_random_bytes(&mut secret).map_err(|error| format!("random: {error}"))?;
    Ok(secret)
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/cloud/mod.rs"));
}
