//! Paired-device Ed25519 registry and Challenge-Response desktop unlock.
//!
//! Root-only device storage lives at `/var/lib/yuos/paired-devices/<uid>.json`
//! (mode `0600`, dir `0700`, `root:root`). Only public keys are stored; no user
//! password ever leaves the OS or enters Agent context.
//!
//! Canonical signing payload (UTF-8):
//! ```text
//! yuos.desktop.unlock.v1\n{challenge_id}\n{nonce_hex}\n{device_id}\n{owner_uid}
//! ```

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;

const DEVICES_DIR: &str = "/var/lib/yuos/paired-devices";
const SIGNING_DOMAIN: &str = "yuos.desktop.unlock.v1";
const MAX_DEVICES_PER_OWNER: usize = 16;
const MAX_PENDING_PER_OWNER: usize = 32;
const DEFAULT_CHALLENGE_TTL_SECS: u64 = 60;
const MIN_CHALLENGE_TTL_SECS: u64 = 10;
const MAX_CHALLENGE_TTL_SECS: u64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairedDevice {
    pub device_id: String,
    pub label: String,
    pub public_key_hex: String,
    pub paired_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DeviceRegistryFile {
    version: u32,
    devices: Vec<PairedDevice>,
}

#[derive(Debug, Clone)]
struct PendingChallenge {
    challenge_id: String,
    nonce_hex: String,
    owner_uid: u32,
    device_id: Option<String>,
    reason: String,
    task_id: Option<String>,
    expires_at: Instant,
}

fn challenges() -> &'static Mutex<HashMap<String, PendingChallenge>> {
    static CHALLENGES: OnceLock<Mutex<HashMap<String, PendingChallenge>>> = OnceLock::new();
    CHALLENGES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn store_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn devices_path(owner_uid: u32) -> PathBuf {
    PathBuf::from(DEVICES_DIR).join(format!("{owner_uid}.json"))
}

fn validate_device_id(id: &str) -> Result<(), BrokerError> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(BrokerError::execution(
            "device_id must be 1..=64 ASCII [A-Za-z0-9._-] characters",
        ));
    }
    Ok(())
}

fn parse_ed25519_public_key(hex_key: &str) -> Result<(VerifyingKey, String), BrokerError> {
    let normalized = hex_key.trim().to_ascii_lowercase();
    let raw = hex::decode(&normalized)
        .map_err(|_| BrokerError::execution("public_key_hex must be 64 hex characters"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| BrokerError::execution("Ed25519 public key must be exactly 32 bytes"))?;
    let key = VerifyingKey::from_bytes(&bytes)
        .map_err(|_| BrokerError::execution("invalid Ed25519 public key"))?;
    Ok((key, normalized))
}

fn parse_ed25519_signature(hex_sig: &str) -> Result<Signature, BrokerError> {
    let raw = hex::decode(hex_sig.trim())
        .map_err(|_| BrokerError::execution("signature_hex must be 128 hex characters"))?;
    let bytes: [u8; 64] = raw
        .try_into()
        .map_err(|_| BrokerError::execution("Ed25519 signature must be exactly 64 bytes"))?;
    Ok(Signature::from_bytes(&bytes))
}

pub fn canonical_signing_message(
    challenge_id: &str,
    nonce_hex: &str,
    device_id: &str,
    owner_uid: u32,
) -> String {
    format!("{SIGNING_DOMAIN}\n{challenge_id}\n{nonce_hex}\n{device_id}\n{owner_uid}")
}

fn read_registry(owner_uid: u32) -> Result<DeviceRegistryFile, BrokerError> {
    let path = devices_path(owner_uid);
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|e| BrokerError::unavailable(format!("corrupt paired-device registry: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DeviceRegistryFile {
            version: 1,
            devices: Vec::new(),
        }),
        Err(e) => Err(BrokerError::unavailable(format!(
            "cannot read paired-device registry: {e}"
        ))),
    }
}

fn write_registry(owner_uid: u32, registry: &DeviceRegistryFile) -> Result<(), BrokerError> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let dir = PathBuf::from(DEVICES_DIR);
    fs::create_dir_all(&dir)
        .map_err(|e| BrokerError::unavailable(format!("create paired-devices dir: {e}")))?;
    #[cfg(unix)]
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));

    let path = devices_path(owner_uid);
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let data = serde_json::to_vec_pretty(registry)
        .map_err(|e| BrokerError::execution(format!("encode paired-device registry: {e}")))?;
    fs::write(&tmp, data)
        .map_err(|e| BrokerError::unavailable(format!("write paired-device registry: {e}")))?;
    #[cfg(unix)]
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, &path)
        .map_err(|e| BrokerError::unavailable(format!("commit paired-device registry: {e}")))?;
    Ok(())
}

fn random_hex(bytes_len: usize) -> String {
    let mut out = String::with_capacity(bytes_len * 2);
    while out.len() < bytes_len * 2 {
        out.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    out.truncate(bytes_len * 2);
    out
}

fn require_direct_owner(client: &ClientIdentity) -> Result<u32, BrokerError> {
    let uid = client.require_uid().map_err(BrokerError::authorization)?;
    if uid == 0 {
        return Err(BrokerError::authorization(
            "paired unlock devices belong to a non-root desktop owner",
        ));
    }
    if client.extension_host.is_some() {
        return Err(BrokerError::authorization(
            "paired unlock devices cannot be managed from an extension host",
        ));
    }
    Ok(uid)
}

pub fn has_paired_devices(owner_uid: u32) -> bool {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    read_registry(owner_uid)
        .map(|reg| !reg.devices.is_empty())
        .unwrap_or(false)
}

pub fn devices(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let owner_uid = require_direct_owner(client)?;
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::execution("action is required (list|pair|unpair)"))?;

    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    match action {
        "list" => {
            let registry = read_registry(owner_uid)?;
            Ok(json!({
                "owner_uid": owner_uid,
                "devices": registry.devices,
            }))
        }
        "pair" => {
            let device_id = params
                .get("device_id")
                .and_then(Value::as_str)
                .ok_or_else(|| BrokerError::execution("device_id is required"))?;
            validate_device_id(device_id)?;
            let label = params
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .unwrap_or(device_id)
                .to_string();
            let key_hex = params
                .get("public_key_hex")
                .and_then(Value::as_str)
                .ok_or_else(|| BrokerError::execution("public_key_hex is required"))?;
            let (_, normalized_key) = parse_ed25519_public_key(key_hex)?;

            let mut registry = read_registry(owner_uid)?;
            registry.version = 1;
            let now = Utc::now().to_rfc3339();
            if let Some(existing) = registry.devices.iter_mut().find(|d| d.device_id == device_id) {
                existing.label = label;
                existing.public_key_hex = normalized_key;
                existing.paired_at = now;
            } else {
                if registry.devices.len() >= MAX_DEVICES_PER_OWNER {
                    return Err(BrokerError::execution(format!(
                        "maximum of {MAX_DEVICES_PER_OWNER} paired devices reached"
                    )));
                }
                registry.devices.push(PairedDevice {
                    device_id: device_id.to_string(),
                    label,
                    public_key_hex: normalized_key,
                    paired_at: now,
                    last_used_at: None,
                });
            }
            write_registry(owner_uid, &registry)?;
            let paired = registry
                .devices
                .into_iter()
                .find(|d| d.device_id == device_id)
                .unwrap();
            Ok(json!({ "status": "paired", "device": paired }))
        }
        "unpair" => {
            let device_id = params
                .get("device_id")
                .and_then(Value::as_str)
                .ok_or_else(|| BrokerError::execution("device_id is required"))?;
            validate_device_id(device_id)?;
            let mut registry = read_registry(owner_uid)?;
            let before = registry.devices.len();
            registry.devices.retain(|d| d.device_id != device_id);
            let removed = registry.devices.len() != before;
            if removed {
                write_registry(owner_uid, &registry)?;
            }
            Ok(json!({ "status": if removed { "unpaired" } else { "not_found" }, "device_id": device_id }))
        }
        other => Err(BrokerError::execution(format!(
            "unsupported device action `{other}`; expected list, pair, or unpair"
        ))),
    }
}

pub fn issue_challenge_for_owner(
    owner_uid: u32,
    device_id: Option<String>,
    reason: String,
    task_id: Option<String>,
    ttl_secs: u64,
) -> Result<Value, BrokerError> {
    if let Some(ref id) = device_id {
        validate_device_id(id)?;
    }
    let ttl = ttl_secs.clamp(MIN_CHALLENGE_TTL_SECS, MAX_CHALLENGE_TTL_SECS);
    {
        let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
        let registry = read_registry(owner_uid)?;
        if registry.devices.is_empty() {
            return Err(BrokerError::unavailable(
                "no paired phone device is registered for this owner",
            ));
        }
        if let Some(ref wanted) = device_id {
            if !registry.devices.iter().any(|d| &d.device_id == wanted) {
                return Err(BrokerError::authorization(format!(
                    "device `{wanted}` is not paired for this owner"
                )));
            }
        }
    }

    let challenge_id = random_hex(16);
    let nonce_hex = random_hex(32);
    let now = Instant::now();
    let expires_at = now + Duration::from_secs(ttl);

    let mut map = challenges().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, c| c.expires_at > now);
    let owner_count = map.values().filter(|c| c.owner_uid == owner_uid).count();
    if owner_count >= MAX_PENDING_PER_OWNER {
        return Err(BrokerError::unavailable(
            "too many pending unlock challenges for this owner",
        ));
    }
    map.insert(
        challenge_id.clone(),
        PendingChallenge {
            challenge_id: challenge_id.clone(),
            nonce_hex: nonce_hex.clone(),
            owner_uid,
            device_id: device_id.clone(),
            reason: reason.clone(),
            task_id: task_id.clone(),
            expires_at,
        },
    );

    Ok(json!({
        "challenge_id": challenge_id,
        "nonce_hex": nonce_hex,
        "owner_uid": owner_uid,
        "device_id": device_id,
        "reason": reason,
        "task_id": task_id,
        "domain": SIGNING_DOMAIN,
        "signing_format": "yuos.desktop.unlock.v1\\n{challenge_id}\\n{nonce_hex}\\n{device_id}\\n{owner_uid}",
        "expires_in_secs": ttl,
    }))
}

pub fn challenge(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let owner_uid = require_direct_owner(client)?;
    let device_id = params
        .get("device_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToOwned::to_owned);
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unlock desktop")
        .chars()
        .take(200)
        .collect::<String>();
    let task_id = params
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToOwned::to_owned);
    let ttl_secs = params
        .get("ttl_secs")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_CHALLENGE_TTL_SECS);
    issue_challenge_for_owner(owner_uid, device_id, reason, task_id, ttl_secs)
}

pub async fn verify(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let owner_uid = require_direct_owner(client)?;
    let peer_pid = client
        .pid
        .ok_or_else(|| BrokerError::authorization("caller PID is unavailable"))?;
    let challenge_id = params
        .get("challenge_id")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::execution("challenge_id is required"))?;
    let device_id = params
        .get("device_id")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::execution("device_id is required"))?;
    validate_device_id(device_id)?;
    let signature_hex = params
        .get("signature_hex")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::execution("signature_hex is required"))?;
    let signature = parse_ed25519_signature(signature_hex)?;

    // Consume the challenge immediately (strictly single-use).
    let pending = {
        let mut map = challenges().lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, c| c.expires_at > now);
        map.remove(challenge_id)
    }
    .ok_or_else(|| BrokerError::authorization("unlock challenge is missing or expired"))?;

    if pending.owner_uid != owner_uid {
        return Err(BrokerError::authorization(
            "unlock challenge belongs to another user",
        ));
    }
    if pending
        .device_id
        .as_deref()
        .is_some_and(|expected| expected != device_id)
    {
        return Err(BrokerError::authorization(
            "unlock challenge is bound to a different paired device",
        ));
    }

    let verifying_key = {
        let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
        let registry = read_registry(owner_uid)?;
        let device = registry
            .devices
            .iter()
            .find(|d| d.device_id == device_id)
            .ok_or_else(|| {
                BrokerError::authorization(format!("device `{device_id}` is not paired"))
            })?;
        parse_ed25519_public_key(&device.public_key_hex)?.0
    };

    let msg = canonical_signing_message(
        &pending.challenge_id,
        &pending.nonce_hex,
        device_id,
        owner_uid,
    );
    verifying_key
        .verify_strict(msg.as_bytes(), &signature)
        .map_err(|_| BrokerError::authorization("invalid Ed25519 unlock signature"))?;

    // Signature verified! Update last_used_at and dispatch native compositor unlock.
    {
        let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut registry) = read_registry(owner_uid) {
            if let Some(device) = registry.devices.iter_mut().find(|d| d.device_id == device_id) {
                device.last_used_at = Some(Utc::now().to_rfc3339());
                let _ = write_registry(owner_uid, &registry);
            }
        }
    }

    #[cfg(target_os = "linux")]
    let unlocked = {
        let control = yuos_display_registry::registry::Registry::get()
            .and_then(|reg| reg.owner_control(owner_uid, peer_pid))
            .map_err(|e| BrokerError::unavailable(format!("authenticated display target: {e}")))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        tokio::task::spawn_blocking(move || control.unlock(deadline))
            .await
            .map_err(|_| BrokerError::unavailable("unlock worker panicked"))?
            .map_err(|e| BrokerError::execution(format!("native unlock failed: {e}")))?
    };

    #[cfg(not(target_os = "linux"))]
    let unlocked = false;

    if !unlocked {
        return Err(BrokerError::unavailable(
            "display host refused unlock request",
        ));
    }

    Ok(json!({
        "unlocked": true,
        "challenge_id": pending.challenge_id,
        "device_id": device_id,
        "task_id": pending.task_id,
        "reason": pending.reason,
    }))
}
