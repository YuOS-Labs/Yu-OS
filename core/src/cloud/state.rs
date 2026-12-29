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

use super::{b64, clock, dir, noise_params, now, unb64, Config, NOISE_IK};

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
/// The latest pairing code for `yu agent serve`, see [`ManualCode`].
const MANUAL: &str = "manual_code.json";
const MANUAL_VERSION: u64 = 1;
const MANUAL_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const MANUAL_LENGTH: usize = 12;
/// All from the creation of the code.
const MANUAL_CODE_SECS: u64 = 300;
const MANUAL_KEPT_SECS: u64 = 600;
/// From the redemption of the code.
const MANUAL_HANDSHAKE_SECS: u64 = 120;
/// Held by every running `yu agent serve`.
const SERVE_LOCK: &str = "serve.lock";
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

/// A pairing code entered by hand. A phone redeems it for a secret of its own,
/// which then authorizes the handshake. A deadline is over once it is reached.
#[derive(Serialize, Deserialize)]
struct ManualCode {
    version: u64,
    state: ManualState,
    code_sha256: String,
    created_at: u64,
    code_expires_at: u64,
    delete_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handshake_expires_at: Option<u64>,
}

impl ManualCode {
    /// Whether the phone holding `secret` may still finish this pairing.
    fn is_open_for(&self, secret_sha256: &str, now: u64) -> bool {
        self.secret_sha256.as_deref() == Some(secret_sha256)
            && self.handshake_expires_at.is_some_and(|expires_at| now < expires_at)
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ManualState {
    Waiting,
    Redeemed,
    Authorized,
}

/// A pairing code as the command that created it knows it.
pub(super) struct IssuedCode {
    pub code: String,
    pub expires_at: u64,
    delete_at: u64,
}

/// The answer to a phone that submitted a pairing code.
pub(super) enum Redemption {
    Accepted { name: String, public_key: String, expires_at: u64 },
    InvalidCode,
    CodeUsed,
    CodeExpired,
    PhoneLimit,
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
    /// A phone redeemed the pairing code but has not connected yet.
    Redeemed,
    Authorized,
    Ended(Ended),
}

/// Why a direct pairing ended without authorizing a phone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ended {
    Expired,
    HandshakeExpired,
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

pub(super) fn is_manual_code(text: &str) -> bool {
    text.len() == MANUAL_LENGTH && text.bytes().all(|byte| MANUAL_ALPHABET.contains(&byte))
}

/// Creates a pairing code. It replaces an earlier one in any state.
pub(super) fn issue_manual_code() -> Result<IssuedCode, String> {
    let mut random = [0u8; MANUAL_LENGTH];
    crate::credential::os_random_bytes(&mut random).map_err(|error| format!("random: {error}"))?;
    let code: String = random
        .iter()
        .map(|byte| char::from(MANUAL_ALPHABET[usize::from(*byte) % MANUAL_ALPHABET.len()]))
        .collect();
    locked(|| {
        let created_at = now();
        let record = ManualCode {
            version: MANUAL_VERSION,
            state: ManualState::Waiting,
            code_sha256: digest(code.as_bytes()),
            created_at,
            code_expires_at: created_at + MANUAL_CODE_SECS,
            delete_at: created_at + MANUAL_KEPT_SECS,
            secret_sha256: None,
            handshake_expires_at: None,
        };
        write(MANUAL, &record)?;
        Ok(IssuedCode {
            code: code.clone(),
            expires_at: record.code_expires_at,
            delete_at: record.delete_at,
        })
    })
}

/// Exchanges a pairing code for this computer's identity. The same phone gets
/// the same answer again until its handshake deadline.
pub(super) fn redeem_manual_code(code: &str, secret_sha256: &str) -> Result<Redemption, String> {
    if !dir().exists() {
        return Ok(Redemption::InvalidCode);
    }
    locked(|| {
        let clock = clock();
        let now = clock.as_secs();
        let Some(mut record) =
            read_manual(now)?.filter(|record| record.code_sha256 == digest(code.as_bytes()))
        else {
            return Ok(Redemption::InvalidCode);
        };
        let Some(identity) = read_versioned::<Identity>(IDENTITY)? else {
            return Ok(Redemption::InvalidCode);
        };
        if record.state == ManualState::Waiting {
            if now >= record.code_expires_at {
                return Ok(Redemption::CodeExpired);
            }
            if read_phones()?.len() >= MAX_PHONES {
                return Ok(Redemption::PhoneLimit);
            }
            record.state = ManualState::Redeemed;
            record.secret_sha256 = Some(secret_sha256.to_string());
            // Rounded up, so the phone never has less than the full time.
            let redeemed_at = now + u64::from(clock.subsec_nanos() > 0);
            record.handshake_expires_at = Some(redeemed_at + MANUAL_HANDSHAKE_SECS);
            write(MANUAL, &record)?;
        }
        match record.handshake_expires_at {
            Some(expires_at) if record.is_open_for(secret_sha256, now) => Ok(Redemption::Accepted {
                name: identity.name,
                public_key: identity.public_key,
                expires_at,
            }),
            _ => Ok(Redemption::CodeUsed),
        }
    })
}

/// Follows a pairing code. The state counts before the time, so a phone
/// authorized just in time is never reported as too late.
pub(super) fn manual_progress(issued: &IssuedCode) -> Result<DirectProgress, String> {
    locked(|| manual_state(issued))
}

/// Withdraws a pairing code unless it already authorized a phone.
pub(super) fn cancel_manual_code(issued: &IssuedCode) -> Result<DirectProgress, String> {
    locked(|| {
        let progress = manual_state(issued)?;
        if matches!(
            progress,
            DirectProgress::Authorized | DirectProgress::Ended(Ended::Replaced)
        ) {
            return Ok(progress);
        }
        remove(MANUAL)?;
        Ok(DirectProgress::Ended(Ended::Cancelled))
    })
}

/// Deletes a pairing code that is no longer kept. Phones are not affected.
pub(super) fn purge_manual_code() -> Result<(), String> {
    snapshot(|| read_manual(now()).map(drop))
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
            let added = source == Channel::Direct && use_manual(phone, &secret, &phones, now)?;
            return Ok(allowed || added);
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
pub(crate) struct Presence {
    _lock: File,
}

/// Announces that phones can reach this computer on the local network.
pub(super) fn announce_lan() -> Result<Presence, String> {
    announce(LAN_LOCK)
}

pub(super) fn announce_serve() -> Result<Presence, String> {
    announce(SERVE_LOCK)
}

pub(super) fn serve_is_announced() -> Result<bool, String> {
    is_announced(SERVE_LOCK)
}

pub(super) fn lan_is_announced() -> Result<bool, String> {
    is_announced(LAN_LOCK)
}

/// Whether any binding file is left, including one from an older version.
pub(super) fn exists() -> Result<bool, String> {
    snapshot(|| {
        Ok([IDENTITY, CLOUD, PHONES, PENDING, USED, MANUAL, LEGACY_CONFIG]
            .iter()
            .any(|file| dir().join(file).exists()))
    })
}

/// Whether this computer was only paired before version 2, which no longer
/// counts.
pub(super) fn is_legacy() -> Result<bool, String> {
    snapshot(|| {
        Ok(read_versioned::<Identity>(IDENTITY)?.is_none() && dir().join(LEGACY_CONFIG).exists())
    })
}

/// Forgets the identity, the binding, all phones and unused pairing secrets.
/// Ended bindings stay listed until the server has deleted them.
pub(super) fn clear_all() -> Result<(), String> {
    with_lock(|| {
        // Uses go first, so that none is applied again after an interruption.
        // The identity goes last, so an interrupted run can be repeated.
        [USED, MANUAL, PHONES, PENDING, CLOUD, LEGACY_CONFIG, IDENTITY]
            .into_iter()
            .try_for_each(remove)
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

/// The pairing code, unless it is no longer kept or the clock was set back
/// before its creation. Such a record is deleted.
fn read_manual(now: u64) -> Result<Option<ManualCode>, String> {
    let Some(record) = read::<ManualCode>(MANUAL)? else { return Ok(None) };
    if record.version != MANUAL_VERSION {
        return Err(invalid(MANUAL));
    }
    if now >= record.delete_at || now < record.created_at {
        remove(MANUAL)?;
        return Ok(None);
    }
    Ok(Some(record))
}

fn manual_state(issued: &IssuedCode) -> Result<DirectProgress, String> {
    let now = now();
    let Some(record) = read_manual(now)? else {
        let kept = now < issued.delete_at;
        return Ok(DirectProgress::Ended(if kept { Ended::Cancelled } else { Ended::Expired }));
    };
    if record.code_sha256 != digest(issued.code.as_bytes()) {
        return Ok(DirectProgress::Ended(Ended::Replaced));
    }
    Ok(match record.state {
        ManualState::Authorized => DirectProgress::Authorized,
        ManualState::Waiting if now < record.code_expires_at => DirectProgress::Waiting,
        ManualState::Waiting => DirectProgress::Ended(Ended::Expired),
        ManualState::Redeemed if record.handshake_expires_at.is_some_and(|at| now < at) => {
            DirectProgress::Redeemed
        }
        ManualState::Redeemed => DirectProgress::Ended(Ended::HandshakeExpired),
    })
}

/// Authorizes `phone` with the secret it redeemed a pairing code for. If only
/// the first write succeeds, the phone's next attempt completes the pairing.
fn use_manual(phone: &str, secret: &str, phones: &[Phone], now: u64) -> Result<bool, String> {
    let Some(mut record) = read_manual(now)?
        .filter(|record| record.state == ManualState::Redeemed && record.is_open_for(secret, now))
    else {
        return Ok(false);
    };
    if phones.len() >= MAX_PHONES && !phones.iter().any(|entry| entry.public_key == phone) {
        return Ok(false);
    }
    let mut updated = phones.to_vec();
    add_channel(&mut updated, phone, Channel::Direct, now);
    if updated != phones {
        write_phones(updated)?;
    }
    record.state = ManualState::Authorized;
    write(MANUAL, &record)?;
    Ok(true)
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
        add_channel(&mut phones, &used.phone, used.via, used.used_at);
        pending.retain(|entry| entry.secret_sha256 != used.secret_sha256);
        used.applied = true;
    }
    if phones != before {
        write_phones(phones)?;
    }
    write(PENDING, &pending)?;
    write(USED, &used)
}

fn add_channel(phones: &mut Vec<Phone>, public_key: &str, via: Channel, now: u64) {
    match phones.iter_mut().find(|phone| phone.public_key == public_key) {
        Some(phone) if phone.via.contains(&via) => {}
        Some(phone) => {
            phone.via.push(via);
            phone.via.sort();
        }
        None => phones.push(Phone {
            public_key: public_key.to_string(),
            via: vec![via],
            added_at: now,
        }),
    }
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
    if via == Channel::Direct {
        remove(MANUAL)?;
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
