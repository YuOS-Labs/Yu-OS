//! `yu cloud`: let the owner's phones reach the agent API, end-to-end
//! encrypted, directly or through the yuos-cloud relay of a Yu account.

mod direct;
mod push;
mod relay;
mod serve;
mod state;

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::yuosd::routes::Command;
pub(crate) use serve::with_phones;
use state::{load_config, save_config, Channel, Progress};

/// Set by release builds; other builds pass `--server`.
const DEFAULT_SERVER: Option<&str> = option_env!("YUOS_CLOUD_SERVER");
const SERVICE: &str = "yuos-cloud.service";
const PAIRING_EXPIRED: &str = "pairing expired; run the command again";
/// One whole request, from connecting to the end of the response.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DELETE_TIMEOUT: Duration = Duration::from_secs(10);
const LEGACY_PAIRING: &str =
    "this computer was paired by an earlier version of Yu OS; pair it with the phone again";
const NOISE_IK: &str = "Noise_IK_25519_ChaChaPoly_SHA256";

/// This computer's identity together with its cloud binding.
#[derive(Clone, Serialize)]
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
        "remove-phone" => remove_phone(args),
        "unpair" => runtime.block_on(unpair(args)),
        "run" => runtime.block_on(run_connector()),
        other => Err(format!(
            "unknown cloud command: {other} (pair, authorize-phone, status, remove-approval, remove-phone, unpair, run)"
        )),
    }
}

/// The per-user service: idle until this computer is paired in any way.
/// Changes are picked up within seconds.
async fn run_connector() -> Result<Value, String> {
    crate::i18n::follow_system_language();
    relay::run().await
}

async fn pair(args: &[String]) -> Result<Value, String> {
    let mut server = DEFAULT_SERVER.map(String::from);
    let mut name = None;
    let mut json_events = false;
    let mut lan = false;
    let mut code = false;
    let mut url = None;
    let mut own_server = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json-events" => {
                json_events = true;
                i += 1;
            }
            "--lan" => {
                lan = true;
                i += 1;
            }
            "--code" => {
                code = true;
                i += 1;
            }
            "--url" => {
                url = Some(args.get(i + 1).ok_or("--url needs a value")?.clone());
                i += 2;
            }
            "--server" => {
                own_server = true;
                let value = args.get(i + 1).ok_or_else(|| format!("{} needs a value", args[i]))?;
                server = Some(value.trim_end_matches('/').to_string());
                i += 2;
            }
            "--name" => {
                let value = args.get(i + 1).ok_or_else(|| format!("{} needs a value", args[i]))?;
                name = Some(value.clone());
                i += 2;
            }
            other => return Err(format!("unknown flag for `pair`: {other}")),
        }
    }
    if usize::from(lan) + usize::from(code) + usize::from(own_server) > 1 {
        return Err("use only one of --lan, --code and --server".into());
    }
    if url.is_some() && !code {
        return Err("--url is the address of `yu agent serve` and needs --code".into());
    }
    if code {
        return direct::pair_code(name.as_deref(), url.as_deref(), json_events).await;
    }
    if lan {
        return direct::pair_lan(name.as_deref(), json_events).await;
    }
    let server = server.ok_or("this build has no Yu cloud server; pass --server URL, or use --lan or --code")?;
    if load_config()?.is_some() {
        return Err(
            "this computer is already bound; use `yu cloud authorize-phone` to add a phone or `yu cloud unpair` first"
                .into(),
        );
    }

    let identity = state::ensure_identity(name.as_deref())?;
    let secret = random_secret()?;
    let created: Value = send(
        reqwest::Client::new()
            .post(format!("{server}/v1/pairings"))
            .json(&json!({
                "name": identity.name,
                "pc_public_key": identity.public_key,
                "bind_secret_hash": b64(&Sha256::digest(secret)),
            })),
        REQUEST_TIMEOUT,
    )
    .await?;
    let field = |key: &str| {
        created[key]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("server response is missing {key}"))
    };
    let pairing_id = field("pairing_id")?;
    let config = Config {
        server,
        name: identity.name,
        device_id: field("device_id")?,
        device_secret: field("device_secret")?,
        public_key: identity.public_key,
        private_key: identity.private_key,
    };
    save_config(&config)?;
    let result = authorize(&config, &pairing_id, &secret, json_events).await;
    if matches!(&result, Ok(value) if value["status"] == "authorized") {
        return result;
    }
    if let Err(error) = state::abandon_cloud_pairing(&config.device_id, &secret) {
        eprintln!("yu cloud: remove the failed binding: {error}");
    }
    // Claimed, but no phone completed the handshake in time.
    result.and(Err(PAIRING_EXPIRED.into()))
}

async fn authorize_phone(args: &[String]) -> Result<Value, String> {
    let json_events = match args {
        [] => false,
        [arg] if arg == "--json-events" => true,
        _ => return Err("usage: yu cloud authorize-phone [--json-events]".into()),
    };
    let config = load_config()?.ok_or("this computer is not bound; run `yu cloud pair`")?;
    let secret = random_secret()?;
    let created: Value = send_bound(
        &config,
        reqwest::Client::new()
            .post(format!("{}/v1/devices/{}/pairings", config.server, config.device_id))
            .json(&json!({ "bind_secret_hash": b64(&Sha256::digest(secret)) })),
        REQUEST_TIMEOUT,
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
    let expires_at = state::issue_cloud_secret(&config.device_id, secret)?;
    let progress = || state::cloud_progress(&config.device_id, secret, expires_at);
    let uri = format!("yuos://bind?p={pairing_id}&k={}&t={}", config.public_key, b64(secret));
    if json_events {
        println!("{}", json!({ "event": "pairing_qr", "uri": uri }));
    } else {
        show_qr("Scan with the Yu app (Computers → Add computer):", &uri)?;
    }

    let client = reqwest::Client::new();
    loop {
        let left = expires_at.saturating_sub(now());
        if left == 0 {
            return Err(PAIRING_EXPIRED.into());
        }
        let status = send_bound(
            config,
            client.get(format!("{}/v1/pairings/{pairing_id}", config.server)),
            REQUEST_TIMEOUT.min(Duration::from_secs(left)),
        )
        .await;
        // A request cut off by the deadline failed because the pairing ended.
        let status = match status {
            Err(_) if now() >= expires_at => return Err(PAIRING_EXPIRED.into()),
            status => status?,
        };
        if status["claimed"].as_bool() == Some(true) {
            break;
        }
        if status["expired"].as_bool() == Some(true) || now() >= expires_at {
            return Err(PAIRING_EXPIRED.into());
        }
        progress()?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if json_events {
        println!("{}", json!({ "event": "pairing_claimed" }));
    } else {
        eprintln!("Claimed. Waiting for the phone to connect…");
    }
    start_connector();

    let status = loop {
        // Read before the check, so that a use just before expiry is seen.
        let expired = now() >= expires_at;
        match progress()? {
            Progress::Authorized => break "authorized",
            Progress::Waiting if expired => break "claimed",
            Progress::Waiting => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    };
    Ok(json!({
        "status": status,
        "name": config.name,
        "device_id": config.device_id,
    }))
}

fn show_qr(prompt: &str, uri: &str) -> Result<(), String> {
    let code = qrcode::QrCode::new(uri.as_bytes()).map_err(|error| format!("QR: {error}"))?;
    let image = code.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build();
    eprintln!("\n{prompt}\n\n{image}\n\n{uri}\n");
    Ok(())
}

/// Starts the connector, now and at every boot.
fn start_connector() {
    // Lingering starts this user's services at boot, so phones reach the
    // computer with nobody signed in.
    let uid = unsafe { libc::getuid() }.to_string();
    if let Err(error) = command("loginctl", &["--no-ask-password", "enable-linger", &uid]) {
        eprintln!("yu cloud: enable-linger: {error}; phones can connect only while you are signed in");
    }
    let _ = command("systemctl", &["--user", "start", SERVICE]);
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
    let cleanup = !state::ended_bindings()?.is_empty();
    let mut status = json!({ "bound": false, "approvals": approvals });
    if let Some(identity) = state::load_identity()? {
        let phones = state::load_phones()?;
        let fingerprints: Vec<String> =
            phones.iter().map(|phone| fingerprint(&phone.public_key)).collect();
        let authorizations: Vec<Value> = phones
            .iter()
            .map(|phone| {
                json!({
                    "id": fingerprint(&phone.public_key),
                    "via": phone.via,
                    "added_at": phone.added_at,
                })
            })
            .collect();
        status["name"] = json!(identity.name);
        status["phones"] = json!(fingerprints);
        status["authorizations"] = json!(authorizations);
        status["lan"] = json!(state::lan_is_announced()?);
        status["serve"] = json!(state::serve_is_announced()?);
        status["service"] =
            json!(command("systemctl", &["--user", "is-active", SERVICE]).unwrap_or_else(|error| error));
    }
    if state::is_legacy()? {
        status["message"] = json!(LEGACY_PAIRING);
    }
    if let Some(config) = load_config()? {
        status["bound"] = json!(true);
        status["server"] = json!(config.server);
        status["device_id"] = json!(config.device_id);
    }
    if cleanup {
        status["cloud_cleanup"] = json!("pending");
    }
    Ok(status)
}

/// How `yu cloud status` and `remove-phone` name a phone.
fn fingerprint(public_key: &str) -> String {
    hex::encode(&Sha256::digest(public_key.as_bytes())[..6])
}

/// Reads an optional `--via direct|cloud`.
fn parse_via(args: &[String], usage: &str) -> Result<Option<Channel>, String> {
    match args {
        [] => Ok(None),
        [flag, value] if flag == "--via" && value == "direct" => Ok(Some(Channel::Direct)),
        [flag, value] if flag == "--via" && value == "cloud" => Ok(Some(Channel::Cloud)),
        _ => Err(format!("usage: {usage}")),
    }
}

fn remove_phone(args: &[String]) -> Result<Value, String> {
    const USAGE: &str = "yu cloud remove-phone <fingerprint> [--via direct|cloud]";
    let Some((id, options)) = args.split_first().filter(|(id, _)| !id.starts_with('-')) else {
        return Err(format!("usage: {USAGE}"));
    };
    let via = parse_via(options, USAGE)?;
    let phone = state::load_phones()?
        .into_iter()
        .find(|phone| fingerprint(&phone.public_key).eq_ignore_ascii_case(id))
        .ok_or_else(|| format!("no authorized phone {id}; see `yu cloud status`"))?;
    if !state::remove_phone(&phone.public_key, via)? {
        return Err(format!("phone {id} has no such authorization; see `yu cloud status`"));
    }
    let left: Vec<Channel> =
        phone.via.into_iter().filter(|channel| via.is_some_and(|via| via != *channel)).collect();
    Ok(json!({ "status": "removed", "phone": fingerprint(&phone.public_key), "via": left }))
}

/// Takes effect on this computer at once, whether or not the server answers.
async fn unpair(args: &[String]) -> Result<Value, String> {
    let bound = match parse_via(args, "yu cloud unpair [--via direct|cloud]")? {
        Some(Channel::Direct) => {
            let removed = state::exists()? && state::remove_channel(Channel::Direct)?;
            return Ok(json!({ "status": if removed { "unbound" } else { "not_bound" } }));
        }
        Some(Channel::Cloud) => state::retire_cloud()?,
        None => {
            if !state::exists()? {
                return Ok(json!({ "status": "not_bound" }));
            }
            for phone in approvals().await?.as_array().into_iter().flatten() {
                push::rpc(Command::PhoneApprovalRemove, json!({ "id": phone["id"] })).await?;
            }
            state::retire_cloud()?;
            state::clear_all()?;
            true
        }
    };
    if !bound {
        return Ok(json!({ "status": "not_bound" }));
    }
    if delete_ended_bindings().await? {
        return Ok(json!({ "status": "unbound" }));
    }
    eprintln!(
        "Unbound on this computer. Yu cloud cannot be reached now; the old record is removed once it \
         can, and until then the phone may show this computer as offline."
    );
    Ok(json!({ "status": "unbound", "cloud_cleanup": "pending" }))
}

/// Asks the server to delete ended bindings, each with its own credentials.
/// Returns whether none is left.
async fn delete_ended_bindings() -> Result<bool, String> {
    let ended = state::ended_bindings()?;
    if ended.is_empty() {
        return Ok(true);
    }
    let client = reqwest::Client::builder()
        .timeout(DELETE_TIMEOUT)
        .build()
        .map_err(|error| format!("HTTP client: {error}"))?;
    let mut clean = true;
    for binding in ended {
        let response = client
            .delete(format!("{}/v1/devices/me", binding.server))
            .header("authorization", format!("Device {}:{}", binding.device_id, binding.device_secret))
            .send()
            .await;
        match response.map(|response| response.status()) {
            Ok(status) if status.is_success() || status == reqwest::StatusCode::UNAUTHORIZED => {
                state::forget_ended_binding(&binding)?;
            }
            _ => clean = false,
        }
    }
    Ok(clean)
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

/// Per-user, independent of an App's `YUOS_DATA_DIR`, so the CLI started from
/// any context and the user service share one binding.
fn dir() -> PathBuf {
    crate::paths::user_data_dir().join("cloud")
}

/// Announces a running `yu agent serve` to `pair --code` until dropped, and
/// returns the data directory both have to share.
pub(crate) fn announce_serve() -> Result<(state::Presence, PathBuf), String> {
    Ok((state::announce_serve()?, crate::paths::user_data_dir()))
}

/// Sends a request with the credentials of `config`. A 401 means that the
/// server no longer knows this binding, which ends it here as well.
async fn send_bound(
    config: &Config,
    request: reqwest::RequestBuilder,
    timeout: Duration,
) -> Result<Value, String> {
    let request = request.header("authorization", config.authorization()).timeout(timeout);
    let response = request.send().await.map_err(|error| format!("reach Yu cloud: {error}"))?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(end_rejected_binding(&config.device_id)?.into());
    }
    read(response).await
}

/// Removes the binding `device_id` after a 401 and says what that means. A
/// newer binding and direct authorizations stay.
fn end_rejected_binding(device_id: &str) -> Result<&'static str, String> {
    state::unbind_cloud(device_id).map(relay::revoked_message)
}

async fn send(request: reqwest::RequestBuilder, timeout: Duration) -> Result<Value, String> {
    let response = request
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| format!("reach Yu cloud: {error}"))?;
    read(response).await
}

async fn read(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let body: Value = match response.json().await {
        Err(error) if error.is_timeout() => return Err(format!("reach Yu cloud: {error}")),
        body => body.unwrap_or(Value::Null),
    };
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
    clock().as_secs()
}

/// Time since the Unix epoch.
fn clock() -> Duration {
    let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    #[cfg(test)]
    let clock =
        clock + Duration::from_secs(tests::CLOCK_AHEAD.load(std::sync::atomic::Ordering::SeqCst));
    clock
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/cloud/mod.rs"));
}
