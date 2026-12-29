//! Owner-only binding state shared by the connector, `yu agent serve` and the
//! `yu cloud` commands.
//!
//! Every operation runs under one cross-process lock, `state.lock`, so a check
//! and the writes it allows are never split. The lock file is never deleted and
//! no caller may hold it across network or system service calls: the operations
//! here are synchronous and touch only local files.
//!
//! Files written before version 2 count as absent. They are never migrated.

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{b64, dir, noise_params, now, unb64, Config, NOISE_IK};

const VERSION: u64 = 2;
const MAX_PHONES: usize = 16;

const IDENTITY: &str = "identity.json";
const CLOUD: &str = "cloud.json";
const PHONES: &str = "phones.json";
const PENDING: &str = "pending.json";
/// Which phone used which pairing secret: lets an interrupted authorization be
/// completed and tells a waiting command about its own QR code.
const USED: &str = "used_secrets.json";
/// Ended cloud bindings the server has not deleted yet; only used to do so.
const CLEANUP: &str = "cloud_cleanup.json";
/// Held by the connector while it listens for phones on the local network.
const LAN_LOCK: &str = "lan.lock";
/// Keeps a use long enough for the waiting command to see it after expiry.
const USED_GRACE_SECS: u64 = 60;
/// Held identity and binding together before version 2; only ever removed.
const LEGACY_CONFIG: &str = "config.json";

/// Where an authorization comes from, and which kind of connection is asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Channel {
    Direct,
    Cloud,
}

impl Channel {
    fn pairing_ttl_secs(self) -> u64 {
        match self {
            Channel::Direct => 300,
            Channel::Cloud => 600,
        }
    }
}

/// This computer's X25519 key, the same for every channel.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Identity {
    version: u64,
    pub name: String,
    pub public_key: String,
    pub private_key: String,
}

#[derive(Serialize, Deserialize)]
struct CloudBinding {
    version: u64,
    server: String,
    device_id: String,
    device_secret: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Phone {
    pub public_key: String,
    pub via: Vec<Channel>,
    pub added_at: u64,
}

impl Phone {
    /// The relay needs `cloud`; a direct connection accepts either channel.
    fn may_connect(&self, source: Channel) -> bool {
        match source {
            Channel::Cloud => self.via.contains(&Channel::Cloud),
            Channel::Direct => !self.via.is_empty(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Phones {
    version: u64,
    phones: Vec<Phone>,
}

#[derive(Serialize, Deserialize)]
struct PendingSecret {
    secret_sha256: String,
    via: Channel,
    expires_at: u64,
}

#[derive(Serialize, Deserialize)]
struct UsedSecret {
    secret_sha256: String,
    via: Channel,
    expires_at: u64,
    phone: String,
    used_at: u64,
    /// Whether `phones.json` and `pending.json` already reflect this use.
    applied: bool,
}

/// An ended cloud binding with the credentials that can only delete itself.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct EndedBinding {
    pub server: String,
    pub device_id: String,
    pub device_secret: String,
}

/// What a command waiting for a direct pairing sees.
#[derive(Debug, PartialEq)]
pub(super) enum DirectProgress {
    Waiting,
    Authorized,
    Ended(Ended),
}

/// Why a direct pairing ended without authorizing a phone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ended {
    Expired,
    Cancelled,
    Replaced,
}

/// What became of a pairing secret shown in a cloud QR code.
#[derive(Debug, PartialEq)]
pub(super) enum Progress {
    Waiting,
    Authorized,
}

/// The identity and cloud binding together, or `None` without a binding.
pub(super) fn load_config() -> Result<Option<Config>, String> {
    snapshot(read_config)
}

/// This computer's identity, or `None` before the first pairing.
pub(super) fn load_identity() -> Result<Option<Identity>, String> {
    snapshot(|| read_versioned(IDENTITY))
}

pub(super) fn load_phones() -> Result<Vec<Phone>, String> {
    snapshot(read_phones)
}

/// Public keys of the phones that may use the relay and receive pushes.
pub(super) fn cloud_phones() -> Result<Vec<String>, String> {
    Ok(load_phones()?
        .into_iter()
        .filter(|phone| phone.via.contains(&Channel::Cloud))
        .map(|phone| phone.public_key)
        .collect())
}

/// Returns this computer's identity, creating it on the first pairing of any
/// kind. A given name renames the computer; its key never changes.
pub(super) fn ensure_identity(name: Option<&str>) -> Result<Identity, String> {
    locked(|| {
        let mut identity = match read_versioned::<Identity>(IDENTITY)? {
            Some(identity) if name.is_none_or(|name| name == identity.name) => return Ok(identity),
            Some(identity) => identity,
            None => {
                let keypair = snow::Builder::new(noise_params(NOISE_IK))
                    .generate_keypair()
                    .map_err(|error| format!("generate key: {error}"))?;
                Identity {
                    version: VERSION,
                    name: crate::sysinfo::hostname(),
                    public_key: b64(&keypair.public),
                    private_key: b64(&keypair.private),
                }
            }
        };
        if let Some(name) = name {
            identity.name = name.to_string();
        }
        write(IDENTITY, &identity)?;
        Ok(identity)
    })
}

/// Stores a new cloud binding. It never replaces another binding or identity,
/// either of which another process may have written during the server request.
pub(super) fn save_config(config: &Config) -> Result<(), String> {
    locked(|| {
        if read_config()?.is_some_and(|current| current.device_id != config.device_id) {
            return Err("this computer was bound by another command".into());
        }
        match read_versioned::<Identity>(IDENTITY)? {
            Some(identity) if identity.public_key != config.public_key => {
                return Err("this computer's identity changed while pairing; run the command again".into());
            }
            Some(_) => {}
            None => write(
                IDENTITY,
                &Identity {
                    version: VERSION,
                    name: config.name.clone(),
                    public_key: config.public_key.clone(),
                    private_key: config.private_key.clone(),
                },
            )?,
        }
        write(
            CLOUD,
            &CloudBinding {
                version: VERSION,
                server: config.server.clone(),
                device_id: config.device_id.clone(),
                device_secret: config.device_secret.clone(),
            },
        )
    })
}

/// Makes `secret` the only valid direct pairing secret and returns when it
/// expires. Only its digest is stored.
pub(super) fn issue_direct_secret(secret: &[u8; 32]) -> Result<u64, String> {
    locked(|| issue(Channel::Direct, secret))
}

/// Like [`issue_direct_secret`] for the cloud binding `device_id`. Refuses a
/// server response that arrives after the computer was bound under another id.
pub(super) fn issue_cloud_secret(device_id: &str, secret: &[u8; 32]) -> Result<u64, String> {
    locked(|| {
        if !is_bound_to(device_id)? {
            return Err("this computer's cloud binding changed; run the command again".into());
        }
        issue(Channel::Cloud, secret)
    })
}

/// Follows a cloud pairing secret issued for `device_id`. Only a phone that
/// used this very secret counts. Fails once the binding is gone, a newer QR
/// code has replaced this one or that phone was removed again.
pub(super) fn cloud_progress(
    device_id: &str,
    secret: &[u8; 32],
    expires_at: u64,
) -> Result<Progress, String> {
    locked(|| {
        if !is_bound_to(device_id)? {
            return Err("this computer is no longer bound; run `yu cloud pair`".into());
        }
        let digest = digest(secret);
        if let Some(used) = read_used()?.into_iter().find(|used| used.secret_sha256 == digest) {
            let authorized = read_phones()?
                .iter()
                .any(|phone| phone.public_key == used.phone && phone.may_connect(Channel::Cloud));
            return if authorized {
                Ok(Progress::Authorized)
            } else {
                Err("the phone's authorization was removed".into())
            };
        }
        // Another command may already have dropped an expired secret, which
        // must not be mistaken for a replaced one.
        if now() >= expires_at
            || read_pending()?.iter().any(|entry| entry.secret_sha256 == digest)
        {
            Ok(Progress::Waiting)
        } else {
            Err("a newer QR code replaced this one".into())
        }
    })
}

/// Follows a direct pairing secret shown in a QR code.
pub(super) fn direct_progress(
    secret: &[u8; 32],
    expires_at: u64,
) -> Result<DirectProgress, String> {
    locked(|| {
        let digest = digest(secret);
        // The use is what counts, even if the phone was removed right after.
        if read_used()?.iter().any(|used| used.secret_sha256 == digest) {
            return Ok(DirectProgress::Authorized);
        }
        if now() >= expires_at {
            return Ok(DirectProgress::Ended(Ended::Expired));
        }
        let pending = read_pending()?;
        Ok(if pending.iter().any(|entry| entry.secret_sha256 == digest) {
            DirectProgress::Waiting
        } else if pending.iter().any(|entry| entry.via == Channel::Direct) {
            DirectProgress::Ended(Ended::Replaced)
        } else {
            DirectProgress::Ended(Ended::Cancelled)
        })
    })
}

/// Makes an unused direct pairing secret invalid. A use that came first stays.
pub(super) fn cancel_direct_secret(
    secret: &[u8; 32],
    expires_at: u64,
) -> Result<DirectProgress, String> {
    locked(|| {
        let digest = digest(secret);
        let mut pending = read_pending()?;
        let before = pending.len();
        pending.retain(|entry| entry.secret_sha256 != digest);
        if pending.len() != before {
            write(PENDING, &pending)?;
        }
        Ok(())
    })?;
    Ok(match direct_progress(secret, expires_at)? {
        DirectProgress::Authorized => DirectProgress::Authorized,
        _ => DirectProgress::Ended(Ended::Cancelled),
    })
}

/// The channels of a phone that may connect from `source`, otherwise `None`.
pub(super) fn connected_phone(phone: &str, source: Channel) -> Result<Option<Vec<Channel>>, String> {
    Ok(load_phones()?
        .into_iter()
        .find(|entry| entry.public_key == phone && entry.may_connect(source))
        .map(|entry| entry.via))
}

/// Decides whether a phone whose key the handshake authenticated may connect
/// from `source`. A valid pairing secret of the same channel in `payload` is
/// used up and adds that channel to the phone.
pub(super) fn authorize_phone_key(
    phone: &str,
    payload: &[u8],
    source: Channel,
) -> Result<bool, String> {
    let secret = serde_json::from_slice::<Value>(payload)
        .ok()
        .and_then(|value| unb64(value["bind_secret"].as_str()?))
        .filter(|secret| secret.len() == 32)
        .map(|secret| digest(&secret));
    locked(|| {
        let phones = read_phones()?;
        let known = phones.iter().find(|entry| entry.public_key == phone);
        let allowed = known.is_some_and(|entry| entry.may_connect(source));
        let Some(secret) = secret else { return Ok(allowed) };

        let now = now();
        let pending = read_pending()?;
        let Some(entry) = pending.iter().find(|entry| {
            entry.via == source && entry.secret_sha256 == secret && entry.expires_at > now
        }) else {
            return Ok(allowed);
        };
        if known.is_none() && phones.len() >= MAX_PHONES {
            return Ok(false);
        }
        // This one write decides which phone gets the secret. If a later write
        // fails, the next operation completes it before doing anything else.
        let mut used = read_used()?;
        used.retain(|used| used.expires_at + USED_GRACE_SECS > now);
        used.push(UsedSecret {
            secret_sha256: secret,
            via: source,
            expires_at: entry.expires_at,
            phone: phone.to_string(),
            used_at: now,
            applied: false,
        });
        write(USED, &used)?;
        apply_used()?;
        Ok(true)
    })
}

/// Removes one phone's authorization for `via`, or for both channels. Returns
/// whether anything changed.
pub(super) fn remove_phone(public_key: &str, via: Option<Channel>) -> Result<bool, String> {
    locked(|| strip_phones(|phone| phone.public_key == public_key, via))
}

/// Removes every phone's authorization for `via` and the channel's unused
/// pairing secret. Returns whether a phone changed.
pub(super) fn remove_channel(via: Channel) -> Result<bool, String> {
    locked(|| clear_channel(via))
}

/// Ends the cloud binding `device_id` after the server rejected it. Leaves
/// everything alone, and returns false, if the computer has since been bound
/// under another id.
pub(super) fn unbind_cloud(device_id: &str) -> Result<bool, String> {
    locked(|| {
        if !is_bound_to(device_id)? {
            return Ok(false);
        }
        clear_cloud()?;
        Ok(true)
    })
}

/// Ends the cloud binding `device_id` whose first pairing failed, unless a
/// phone was authorized after all or a newer QR code is waiting for one.
pub(super) fn abandon_cloud_pairing(device_id: &str, secret: &[u8; 32]) -> Result<bool, String> {
    locked(|| {
        let (now, digest) = (now(), digest(secret));
        if !is_bound_to(device_id)?
            || read_phones()?.iter().any(|phone| phone.via.contains(&Channel::Cloud))
            || read_pending()?.iter().any(|entry| {
                entry.via == Channel::Cloud
                    && entry.expires_at > now
                    && entry.secret_sha256 != digest
            })
        {
            return Ok(false);
        }
        clear_cloud()?;
        Ok(true)
    })
}

/// Ends the cloud binding at the owner's request and keeps its credentials
/// until the server has deleted it. Returns whether the computer was bound.
pub(super) fn retire_cloud() -> Result<bool, String> {
    if !dir().exists() {
        return Ok(false);
    }
    locked(|| {
        let binding = read_versioned::<CloudBinding>(CLOUD)?;
        if let Some(binding) = &binding {
            let ended = EndedBinding {
                server: binding.server.clone(),
                device_id: binding.device_id.clone(),
                device_secret: binding.device_secret.clone(),
            };
            let mut list = read_cleanup()?;
            if !list.contains(&ended) {
                list.push(ended);
                write(CLEANUP, &list)?;
            }
        }
        clear_cloud()?;
        Ok(binding.is_some())
    })
}

/// Bindings the server still has to delete. An interrupted [`retire_cloud`]
/// may have listed the one still in use, which is left out.
pub(super) fn ended_bindings() -> Result<Vec<EndedBinding>, String> {
    snapshot(|| {
        let mut list = read_cleanup()?;
        if let Some(current) = read_versioned::<CloudBinding>(CLOUD)? {
            list.retain(|ended| ended.device_id != current.device_id);
        }
        Ok(list)
    })
}

pub(super) fn forget_ended_binding(ended: &EndedBinding) -> Result<(), String> {
    locked(|| {
        let mut list = read_cleanup()?;
        list.retain(|entry| entry != ended);
        if list.is_empty() {
            remove(CLEANUP)
        } else {
            write(CLEANUP, &list)
        }
    })
}

/// Tells other processes that this one is running, until dropped or killed.
pub(super) struct Presence {
    _lock: File,
}

/// Announces that phones can reach this computer on the local network.
pub(super) fn announce_lan() -> Result<Presence, String> {
    announce(LAN_LOCK)
}

pub(super) fn lan_is_announced() -> Result<bool, String> {
    is_announced(LAN_LOCK)
}

/// Whether any binding file is left, including one from an older version.
pub(super) fn exists() -> Result<bool, String> {
    snapshot(|| {
        Ok([IDENTITY, CLOUD, PHONES, PENDING, USED, LEGACY_CONFIG]
            .iter()
            .any(|file| dir().join(file).exists()))
    })
}

/// Forgets the identity, the binding, all phones and unused pairing secrets.
/// Ended bindings stay listed until the server has deleted them.
pub(super) fn clear_all() -> Result<(), String> {
    with_lock(|| {
        // Uses go first, so that none is applied again after an interruption.
        // The identity goes last, so an interrupted run can be repeated.
        [USED, PHONES, PENDING, CLOUD, LEGACY_CONFIG, IDENTITY].into_iter().try_for_each(remove)
    })
}

// The functions below expect the caller to hold the lock.

fn read_config() -> Result<Option<Config>, String> {
    let (Some(identity), Some(cloud)) =
        (read_versioned::<Identity>(IDENTITY)?, read_versioned::<CloudBinding>(CLOUD)?)
    else {
        return Ok(None);
    };
    Ok(Some(Config {
        server: cloud.server,
        name: identity.name,
        device_id: cloud.device_id,
        device_secret: cloud.device_secret,
        public_key: identity.public_key,
        private_key: identity.private_key,
    }))
}

fn is_bound_to(device_id: &str) -> Result<bool, String> {
    Ok(read_versioned::<CloudBinding>(CLOUD)?.is_some_and(|cloud| cloud.device_id == device_id))
}

fn read_phones() -> Result<Vec<Phone>, String> {
    Ok(read_versioned::<Phones>(PHONES)?.map(|file| file.phones).unwrap_or_default())
}

fn write_phones(phones: Vec<Phone>) -> Result<(), String> {
    write(PHONES, &Phones { version: VERSION, phones })
}

/// The file has no version; entries without a digest are from an older one.
fn read_pending() -> Result<Vec<PendingSecret>, String> {
    let entries: Vec<Value> = read(PENDING)?.unwrap_or_default();
    entries
        .into_iter()
        .filter(|entry| entry.get("secret_sha256").is_some())
        .map(|entry| serde_json::from_value(entry).map_err(|_| invalid(PENDING)))
        .collect()
}

fn read_cleanup() -> Result<Vec<EndedBinding>, String> {
    Ok(read(CLEANUP)?.unwrap_or_default())
}

fn read_used() -> Result<Vec<UsedSecret>, String> {
    Ok(read(USED)?.unwrap_or_default())
}

fn issue(channel: Channel, secret: &[u8; 32]) -> Result<u64, String> {
    let now = now();
    let expires_at = now + channel.pairing_ttl_secs();
    let mut pending = read_pending()?;
    pending.retain(|entry| entry.expires_at > now && entry.via != channel);
    pending.push(PendingSecret { secret_sha256: digest(secret), via: channel, expires_at });
    write(PENDING, &pending)?;
    Ok(expires_at)
}

/// Brings the phones and pending secrets up to date with recorded uses. Safe
/// to repeat: no other operation runs while a use is not applied.
fn apply_used() -> Result<(), String> {
    let mut used = read_used()?;
    if used.iter().all(|used| used.applied) {
        return Ok(());
    }
    let before = read_phones()?;
    let mut phones = before.clone();
    let mut pending = read_pending()?;
    for used in used.iter_mut().filter(|used| !used.applied) {
        match phones.iter_mut().find(|phone| phone.public_key == used.phone) {
            Some(phone) if phone.via.contains(&used.via) => {}
            Some(phone) => {
                phone.via.push(used.via);
                phone.via.sort();
            }
            None => phones.push(Phone {
                public_key: used.phone.clone(),
                via: vec![used.via],
                added_at: used.used_at,
            }),
        }
        pending.retain(|entry| entry.secret_sha256 != used.secret_sha256);
        used.applied = true;
    }
    if phones != before {
        write_phones(phones)?;
    }
    write(PENDING, &pending)?;
    write(USED, &used)
}

/// Clears `cloud.json` last, so that an interrupted run is repeated on the
/// server's next rejection.
fn clear_cloud() -> Result<(), String> {
    clear_channel(Channel::Cloud)?;
    remove(CLOUD)
}

fn clear_channel(via: Channel) -> Result<bool, String> {
    let mut pending = read_pending()?;
    let before = pending.len();
    pending.retain(|entry| entry.via != via);
    if pending.len() != before {
        write(PENDING, &pending)?;
    }
    strip_phones(|_| true, Some(via))
}

fn strip_phones(matches: impl Fn(&Phone) -> bool, via: Option<Channel>) -> Result<bool, String> {
    let before = read_phones()?;
    let mut phones = before.clone();
    for phone in phones.iter_mut().filter(|phone| matches(phone)) {
        phone.via.retain(|channel| via.is_some_and(|via| *channel != via));
    }
    phones.retain(|phone| !phone.via.is_empty());
    let changed = phones != before;
    if changed {
        write_phones(phones)?;
    }
    Ok(changed)
}

fn digest(secret: &[u8]) -> String {
    hex::encode(Sha256::digest(secret))
}

/// Runs `operation` under the lock, after completing an interrupted one.
fn locked<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    with_lock(|| {
        apply_used()?;
        operation()
    })
}

fn with_lock<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let dir = dir();
    crate::storage::ensure_private_dir(&dir)
        .map_err(|error| format!("secure {}: {error}", dir.display()))?;
    crate::filelock::with_exclusive_path_lock(&dir.join("state"), operation)
}

fn announce(file: &str) -> Result<Presence, String> {
    let (dir, path) = (dir(), dir().join(file));
    crate::storage::ensure_private_dir(&dir)
        .map_err(|error| format!("secure {}: {error}", dir.display()))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|error| format!("open {}: {error}", path.display()))?;
    // Waits only for a check in progress, see `is_announced`.
    flock(&lock, libc::LOCK_SH).map_err(|error| format!("lock {}: {error}", path.display()))?;
    Ok(Presence { _lock: lock })
}

fn is_announced(file: &str) -> Result<bool, String> {
    let path = dir().join(file);
    let lock = match File::open(&path) {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("open {}: {error}", path.display())),
    };
    match flock(&lock, libc::LOCK_EX | libc::LOCK_NB) {
        Ok(()) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(true),
        Err(error) => Err(format!("lock {}: {error}", path.display())),
    }
}

/// Released when the file is closed, including by the end of the process.
fn flock(file: &File, operation: i32) -> std::io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), operation) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// A locked read that leaves a never paired computer without a directory.
fn snapshot<T: Default>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if dir().exists() {
        locked(operation)
    } else {
        Ok(T::default())
    }
}

fn read<T: DeserializeOwned>(file: &str) -> Result<Option<T>, String> {
    let path = dir().join(file);
    match std::fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map(Some).map_err(|_| invalid(file)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn read_versioned<T: DeserializeOwned>(file: &str) -> Result<Option<T>, String> {
    let Some(value) = read::<Value>(file)? else { return Ok(None) };
    match value.get("version").and_then(Value::as_u64) {
        Some(VERSION) => serde_json::from_value(value).map(Some).map_err(|_| invalid(file)),
        Some(newer) if newer > VERSION => {
            Err(format!("{} is from a newer version of Yu OS", dir().join(file).display()))
        }
        _ => Ok(None),
    }
}

/// Parser errors can quote the content, which may be a secret.
fn invalid(file: &str) -> String {
    format!("{}: invalid contents", dir().join(file).display())
}

fn write(file: &str, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    crate::filelock::write_locked(&dir().join(file), &text)
}

/// Deletes a data file and what an interrupted write of it may have left.
fn remove(file: &str) -> Result<(), String> {
    let path = dir().join(file);
    remove_file(&path.with_extension("tmp"))?;
    remove_file(&path)
}

fn remove_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/cloud/state.rs"));
}
