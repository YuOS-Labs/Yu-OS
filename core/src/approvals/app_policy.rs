//! Owner/App policy stored with the existing root-owned approval generations.
//! Restoration removes a deny gate, never the manifest or launcher's ceiling.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::caps::{Cap, CapSet, Verb};

pub const SESSION_PREFIX: &str = "app-permission:";
pub const COARSE_SESSION_PREFIX: &str = "app-coarse:";
pub const APP_CALL_SESSION_PREFIX: &str = "app-call:";

use crate::apps::permission_review::RequestedPermission;
use crate::caps::{AppPermission, PermissionTier};
use crate::i18n::LocalizedStr;
use crate::provenance::runtime::PackageRef;
use crate::provenance::Ceiling;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoarsePermissionState {
    Granted,
    Revoked,
    AskOnFirstUse,
    SettingsOnlyDisabled,
}

impl CoarsePermissionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Revoked => "revoked",
            Self::AskOnFirstUse => "ask",
            Self::SettingsOnlyDisabled => "disabled",
        }
    }

    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Granted)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct OwnerCoarseStore {
    #[serde(default)]
    apps: BTreeMap<String, BTreeMap<String, bool>>,
    #[serde(default)]
    app_calls: BTreeMap<String, BTreeMap<String, bool>>,
    #[serde(default)]
    background_notified: Vec<String>,
    /// Who signed the App each of these choices is about.
    #[serde(default)]
    publishers: BTreeMap<String, String>,
}

impl OwnerCoarseStore {
    /// Drop what was decided about one App, including who may call it.
    fn forget(&mut self, app_id: &str) {
        self.apps.remove(app_id);
        self.app_calls.remove(app_id);
        for targets in self.app_calls.values_mut() {
            targets.retain(|target, _| target.split('/').next() != Some(app_id));
        }
        self.background_notified.retain(|id| id != app_id);
        self.publishers.remove(app_id);
    }
}

fn coarse_store_dir() -> std::path::PathBuf {
    super::root().join("coarse_permissions")
}

fn coarse_store_path(owner: u32) -> std::path::PathBuf {
    coarse_store_dir().join(format!("{owner}.json"))
}

fn read_coarse_store_unlocked(owner: u32) -> Result<OwnerCoarseStore, String> {
    let path = coarse_store_path(owner);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("parse coarse App permissions {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(OwnerCoarseStore::default()),
        Err(error) => Err(format!("read coarse App permissions {}: {error}", path.display())),
    }
}

fn write_coarse_store_unlocked(owner: u32, store: &OwnerCoarseStore) -> Result<(), String> {
    let path = coarse_store_path(owner);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create coarse App permissions dir: {error}"))?;
    }
    let payload = serde_json::to_vec_pretty(store)
        .map_err(|error| format!("serialize coarse App permissions: {error}"))?;
    super::write_atomic(&path, &payload)
        .map_err(|error| format!("write coarse App permissions {}: {error}", path.display()))
}

pub fn coarse_prompt_session(uid: u32, app_id: &str, perm: AppPermission) -> String {
    format!("{COARSE_SESSION_PREFIX}{uid}:{app_id}:{}", perm.as_str())
}

pub fn parse_coarse_prompt_session(session: &str) -> Option<(u32, &str, AppPermission)> {
    let rest = session.strip_prefix(COARSE_SESSION_PREFIX)?;
    let mut parts = rest.splitn(3, ':');
    let uid = parts.next()?.parse::<u32>().ok()?;
    let app_id = parts.next()?;
    let perm = AppPermission::parse(parts.next()?)?;
    Some((uid, app_id, perm))
}

pub fn coarse_choices(uid: u32, app_id: &str) -> Result<BTreeMap<AppPermission, bool>, String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        let store = read_coarse_store_unlocked(uid)?;
        let mut out = BTreeMap::new();
        if let Some(entries) = store.apps.get(app_id) {
            for (name, &allowed) in entries {
                if let Some(perm) = AppPermission::parse(name) {
                    out.insert(perm, allowed);
                }
            }
        }
        Ok(out)
    })
}

pub fn all_owner_coarse_choices(
    uid: u32,
) -> Result<BTreeMap<String, BTreeMap<AppPermission, bool>>, String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        let store = read_coarse_store_unlocked(uid)?;
        let mut out = BTreeMap::new();
        for (app_id, entries) in store.apps {
            let mut app_map = BTreeMap::new();
            for (name, allowed) in entries {
                if let Some(perm) = AppPermission::parse(&name) {
                    app_map.insert(perm, allowed);
                }
            }
            out.insert(app_id, app_map);
        }
        Ok(out)
    })
}

pub(super) fn set_coarse_permission_locked(
    uid: u32,
    app_id: &str,
    perm: AppPermission,
    allowed: bool,
) -> Result<(), String> {
    let mut store = read_coarse_store_unlocked(uid)?;
    store
        .apps
        .entry(app_id.to_string())
        .or_default()
        .insert(perm.as_str().to_string(), allowed);
    write_coarse_store_unlocked(uid, &store)
}

/// The owner's record as it stood before a confirmed review was applied.
pub(super) struct BeforeReview(OwnerCoarseStore);

/// Record a confirmed review's choices for one App in a single write.
///
/// The review asked only about permissions the owner had not answered yet,
/// so an answer found here was given after the confirmation, in Settings or
/// by a denial or revocation. That later answer stands; the confirmed one
/// fills only what is still unanswered. Nothing is written when nothing
/// changes. The returned record puts everything back with
/// [`restore_review_locked`] if the review cannot be closed.
///
/// A write that fails may already have replaced the record, so a failure
/// here puts the earlier record back before it is reported, and says so if
/// it could not.
pub(super) fn apply_review_choices_locked(
    uid: u32,
    package: &PackageRef,
    choices: &Choices,
) -> Result<BeforeReview, String> {
    let before = read_coarse_store_unlocked(uid)?;
    let mut store = before.clone();
    let publisher = package.publisher_key_id.as_deref().unwrap_or_default();
    if store.publishers.get(&package.id).is_some_and(|known| known != publisher) {
        store.forget(&package.id);
    }
    store.publishers.insert(package.id.clone(), publisher.to_string());
    for (name, &allowed) in choices {
        if AppPermission::parse(name).is_some() {
            store
                .apps
                .entry(package.id.clone())
                .or_default()
                .entry(name.clone())
                .or_insert(allowed);
        }
    }
    let before = BeforeReview(before);
    if store != before.0 {
        if let Err(error) = write_coarse_store_unlocked(uid, &store) {
            return Err(match restore_review_locked(uid, &before) {
                Ok(()) => error,
                Err(restore) => format!(
                    "{error}; the App permission choices may be in effect and could not be restored: {restore}"
                ),
            });
        }
    }
    Ok(before)
}

/// Put the owner's record back as it was. Succeeds only once the record is
/// read back unchanged, whatever the write itself reported.
pub(super) fn restore_review_locked(uid: u32, before: &BeforeReview) -> Result<(), String> {
    if read_coarse_store_unlocked(uid).is_ok_and(|current| current == before.0) {
        return Ok(());
    }
    let written = write_coarse_store_unlocked(uid, &before.0);
    if read_coarse_store_unlocked(uid).is_ok_and(|current| current == before.0) {
        return Ok(());
    }
    Err(written
        .err()
        .unwrap_or_else(|| "the earlier App permission choices could not be read back".into()))
}

pub fn set_coarse_permission(
    uid: u32,
    app_id: &str,
    perm: AppPermission,
    allowed: bool,
) -> Result<(), String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        set_coarse_permission_locked(uid, app_id, perm, allowed)
    })
}

/// Save the owner's answer to an App's request; it holds until Settings changes it.
pub(super) fn record_coarse_prompt_decision_locked(
    resolved: &super::Resolved,
) -> Result<(), String> {
    let allowed = resolved.decision.outcome == super::Outcome::Approved;
    if let Some((uid, app_id, perm)) = parse_coarse_prompt_session(&resolved.request.session) {
        set_coarse_permission_locked(uid, app_id, perm, allowed)
    } else if let Some((uid, caller_id, target)) =
        parse_app_call_prompt_session(&resolved.request.session)
    {
        set_app_call_permission_locked(uid, caller_id, target, allowed)
    } else {
        Ok(())
    }
}

/// An App permission is on or off: its request has no one-time answer.
pub(super) fn is_app_permission_prompt(session: &str) -> bool {
    session.starts_with(COARSE_SESSION_PREFIX) || session.starts_with(APP_CALL_SESSION_PREFIX)
}

pub(super) fn settle_publisher_locked(uid: u32, package: &PackageRef) -> Result<(), String> {
    let publisher = package.publisher_key_id.as_deref().unwrap_or_default();
    let mut store = read_coarse_store_unlocked(uid)?;
    match store.publishers.get(&package.id) {
        Some(known) if known == publisher => return Ok(()),
        Some(_) => store.forget(&package.id),
        None => {}
    }
    store.publishers.insert(package.id.clone(), publisher.to_string());
    write_coarse_store_unlocked(uid, &store)
}

/// An App signed by someone else does not inherit the choices made about the
/// App it replaced.
pub(crate) fn settle_publisher(uid: u32, package: &PackageRef) -> Result<(), String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        settle_publisher_locked(uid, package)
    })
}

/// An uninstalled App leaves no choices behind, for any user.
pub(crate) fn forget_app(app_id: &str) -> Result<(), String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        let entries = match std::fs::read_dir(coarse_store_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("read App permissions: {error}")),
        };
        for entry in entries {
            let path = entry.map_err(|error| format!("read App permissions: {error}"))?.path();
            let Some(owner) = path
                .file_name()
                .and_then(|name| name.to_str()?.strip_suffix(".json")?.parse().ok())
            else {
                continue;
            };
            let saved = read_coarse_store_unlocked(owner)?;
            let mut store = saved.clone();
            store.forget(app_id);
            if store != saved {
                write_coarse_store_unlocked(owner, &store)?;
            }
        }
        Ok(())
    })
}

pub fn app_call_prompt_session(uid: u32, caller_id: &str, target: &str) -> String {
    format!("{APP_CALL_SESSION_PREFIX}{uid}:{caller_id}:{target}")
}

pub fn parse_app_call_prompt_session(session: &str) -> Option<(u32, &str, &str)> {
    let rest = session.strip_prefix(APP_CALL_SESSION_PREFIX)?;
    let mut parts = rest.splitn(3, ':');
    let uid = parts.next()?.parse::<u32>().ok()?;
    let caller_id = parts.next()?;
    let target = parts.next()?;
    crate::caps::Manifest::parse_app_call(target)?;
    Some((uid, caller_id, target))
}

fn set_app_call_permission_locked(
    uid: u32,
    caller_id: &str,
    target: &str,
    allowed: bool,
) -> Result<(), String> {
    let mut store = read_coarse_store_unlocked(uid)?;
    store
        .app_calls
        .entry(caller_id.to_string())
        .or_default()
        .insert(target.to_string(), allowed);
    write_coarse_store_unlocked(uid, &store)
}

pub fn set_app_call_permission(
    uid: u32,
    caller_id: &str,
    target: &str,
    allowed: bool,
) -> Result<(), String> {
    if crate::caps::Manifest::parse_app_call(target).is_none() {
        return Err("App call target must be `<app-id>/<tool>`".into());
    }
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        set_app_call_permission_locked(uid, caller_id, target, allowed)
    })
}

fn answers_digest_of(store: &OwnerCoarseStore, app_id: &str) -> Result<String, String> {
    let answers = serde_json::to_vec(&(store.apps.get(app_id), store.app_calls.get(app_id)))
        .map_err(|error| format!("serialize App permission answers: {error}"))?;
    Ok(format!("{:x}", Sha256::digest(answers)))
}

/// One digest over every answer saved for an App: its permissions and the
/// Apps it may call. It changes whenever any of them is set or cleared.
pub(crate) fn answers_digest(uid: u32, app_id: &str) -> Result<String, String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        answers_digest_of(&read_coarse_store_unlocked(uid)?, app_id)
    })
}

/// What a choice in the system Settings window is about.
#[derive(Clone, Copy)]
pub(crate) enum SettingsChoice<'a> {
    Permission(AppPermission),
    AppCall(&'a str),
}

/// Save one choice made in the system Settings window.
///
/// `shown` is the [`answers_digest`] the owner was looking at. The saved
/// answers are compared with it under the same lock every writer takes, so a
/// choice made on an older view never replaces a denial or revocation saved
/// since. Returns `false`, having changed nothing, when the view is stale.
pub(crate) fn set_settings_choice(
    uid: u32,
    app_id: &str,
    choice: SettingsChoice<'_>,
    allowed: bool,
    shown: Option<&str>,
) -> Result<bool, String> {
    if let SettingsChoice::AppCall(target) = choice {
        if crate::caps::Manifest::parse_app_call(target).is_none() {
            return Err("App call target must be `<app-id>/<tool>`".into());
        }
    }
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        if let Some(shown) = shown {
            if answers_digest_of(&read_coarse_store_unlocked(uid)?, app_id)? != shown {
                return Ok(false);
            }
        }
        match choice {
            SettingsChoice::Permission(perm) => {
                set_coarse_permission_locked(uid, app_id, perm, allowed)?
            }
            SettingsChoice::AppCall(target) => {
                set_app_call_permission_locked(uid, app_id, target, allowed)?
            }
        }
        Ok(true)
    })
}

pub fn app_call_choices(uid: u32, caller_id: &str) -> Result<BTreeMap<String, bool>, String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        let store = read_coarse_store_unlocked(uid)?;
        Ok(store.app_calls.get(caller_id).cloned().unwrap_or_default())
    })
}

pub fn mark_background_notified(uid: u32, app_id: &str) -> Result<bool, String> {
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        let mut store = read_coarse_store_unlocked(uid)?;
        if store.background_notified.iter().any(|entry| entry == app_id) {
            return Ok(false);
        }
        store.background_notified.push(app_id.to_string());
        write_coarse_store_unlocked(uid, &store)?;
        Ok(true)
    })
}

pub fn effective_coarse_state(
    uid: u32,
    app_id: &str,
    perm: AppPermission,
) -> Result<CoarsePermissionState, String> {
    let choices = coarse_choices(uid, app_id)?;
    if let Some(&allowed) = choices.get(&perm) {
        return Ok(if allowed {
            CoarsePermissionState::Granted
        } else {
            CoarsePermissionState::Revoked
        });
    }
    let rep = perm.representative_cap();
    for block in blocks(uid, app_id)? {
        if (block.cap.covers(&rep) || rep.covers(&block.cap)) && !block.enabled(uid, app_id)? {
            return Ok(CoarsePermissionState::Revoked);
        }
    }
    Ok(match perm.tier() {
        PermissionTier::Entitlement => CoarsePermissionState::Granted,
        PermissionTier::Privacy => CoarsePermissionState::AskOnFirstUse,
        PermissionTier::SettingsOnly => CoarsePermissionState::SettingsOnlyDisabled,
    })
}

pub(crate) type Choices = BTreeMap<String, bool>;

/// Every switch this owner saved for one App, by permission name.
pub(crate) fn saved_choices(owner: u32, package: &PackageRef) -> Result<Choices, String> {
    let mut store = read_coarse_store_unlocked(owner)?;
    let publisher = package.publisher_key_id.as_deref().unwrap_or_default();
    if store.publishers.get(&package.id).is_some_and(|known| known != publisher) {
        return Ok(Choices::new());
    }
    Ok(store.apps.remove(&package.id).unwrap_or_default())
}

impl RequestedPermission {
    pub(crate) fn decision_id(&self) -> Result<String, String> {
        Ok(self.permission.as_str().to_string())
    }

    pub(crate) fn persistent_cap(&self, ceiling: &Ceiling) -> Option<Cap> {
        // Only Settings turns these on; installing an App never offers them.
        if self.permission.tier() == PermissionTier::SettingsOnly {
            return None;
        }
        let cap = self.permission.representative_cap();
        ceiling.allows_cap(&cap).then_some(cap)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub cap: Cap,
    pub generation: u32,
    #[serde(default)]
    pub(super) restored_in_settings: bool,
}

/// Durable consent to remove one deny gate, not a redeemable execution grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestorationBinding {
    pub authorization: super::ApprovalAuthorization,
    pub generation: u32,
    pub reference: String,
}

impl Block {
    pub fn session(&self, uid: u32, app: &str) -> String {
        let digest = Sha256::digest(serde_json::to_vec(&self.cap).expect("cap serialization"));
        format!("{SESSION_PREFIX}{uid}:{app}:{}:{digest:x}", self.generation)
    }

    pub fn enabled(&self, uid: u32, app: &str) -> Result<bool, String> {
        super::ensure_dirs().map_err(|error| format!("approvals dir: {error}"))?;
        crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
            // A reader holding an older snapshot cannot revive it after re-revoke.
            if !blocks(uid, app)?.contains(self) {
                return Ok(false);
            }
            if self.restored_in_settings {
                return Ok(true);
            }
            let session = self.session(uid, app);
            let generation = super::generations::current(Some(uid), &session)?;
            let (capability, risk) =
                super::canonical_capability(self.cap.verb, self.cap.scope.clone())?;
            let expected = super::ApprovalAuthorization {
                owner_uid: Some(uid),
                session,
                capability,
                risk,
                context: None,
                execution: None,
                resume_request_id: None,
                resumable_until: None,
                operation_digest: None,
            };
            let entries = std::fs::read_dir(super::approved_dir())
                .map_err(|error| format!("read App permission restoration receipts: {error}"))?;
            let mut enabled = false;
            for entry in entries {
                let path = entry
                    .map_err(|error| format!("read approval entry: {error}"))?
                    .path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    enabled |= matching_receipt(&path, &expected, generation)?;
                }
            }
            Ok(enabled)
        })
    }
}

fn matching_receipt(
    path: &std::path::Path,
    expected: &super::ApprovalAuthorization,
    generation: u32,
) -> Result<bool, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| format!("read approval receipt {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("inspect approval receipt: {error}"))?;
    if !metadata.is_file()
        || metadata.mode() & 0o022 != 0
        || metadata.nlink() != 1
        || (unsafe { libc::geteuid() } == 0 && metadata.uid() != 0)
    {
        return Err("App permission receipt must be a private, root-owned regular file".into());
    }
    let resolved: super::Resolved = serde_json::from_reader(file)
        .map_err(|error| format!("parse approval receipt {}: {error}", path.display()))?;
    if resolved.request.session != expected.session
        || resolved.request.owner_uid != expected.owner_uid
        || resolved.request.risk != Some(expected.risk)
        || resolved.decision.outcome != super::Outcome::Approved
        || resolved.decision.duration != Some(super::GrantDuration::Forever)
        || path.file_stem() != Some(std::ffi::OsStr::new(&resolved.request.id))
    {
        return Ok(false);
    }
    if super::authorization_for_request(&resolved.request).as_ref() != Ok(expected) {
        return Ok(false);
    }
    let (authorization, approved_generation) =
        match (&resolved.decision.restoration, &resolved.decision.grant) {
            (Some(binding), None) => (&binding.authorization, Some(binding.generation)),
            // Upgrade the interpretation, not the files: old Settings approvals
            // already bind the exact owner/App/capability and both generations.
            // Their execution TTL/use budget never described the deny gate.
            (None, Some(binding)) => {
                let Some(authorization) = &binding.authorization else {
                    return Ok(false);
                };
                (authorization, binding.generation)
            }
            _ => return Ok(false),
        };
    Ok(authorization == expected && approved_generation == Some(generation))
}

pub(crate) const REQUEST_STALE: LocalizedStr = LocalizedStr::new(
    "App permission request is stale or does not match the owner/App policy",
)
.zh("此 App 权限请求已失效，或与所有者的 App 策略不符");

/// Recheck under the approval store lock as well as at the trusted broker
/// entry point, so a revocation cannot race a previously validated decision.
pub(crate) fn validate_request(request: &super::Request) -> Result<(u32, String), String> {
    let uid = request
        .owner_uid
        .ok_or("App permission approval has no owner")?;
    if request.context.is_some()
        || request.execution.is_some()
        || request.resumable_until.is_some()
        || request.operation_digest.is_some()
    {
        return Err("App permission restoration cannot carry execution authority".into());
    }
    let app = request
        .session
        .strip_prefix(SESSION_PREFIX)
        .and_then(|rest| rest.split(':').nth(1))
        .ok_or("invalid App permission session")?;
    if !blocks(uid, app)?.iter().any(|block| {
        supported(block.cap.verb)
            && block.session(uid, app) == request.session
            && block.cap.verb.as_str() == request.verb
            && block.cap.scope == request.scope
    }) {
        return Err(REQUEST_STALE.en().into());
    }
    Ok((uid, app.to_string()))
}

/// Every non-system App permission verb is manageable through the coarse permission store.
pub fn supported(verb: Verb) -> bool {
    !crate::caps::is_forbidden_for_third_party(verb)
}

pub fn blocks(uid: u32, app: &str) -> Result<Vec<Block>, String> {
    super::generations::app_blocks(uid, app)
}

/// Everything the owner decided about one App's permissions. A running Host
/// that started under another snapshot must restart.
pub(crate) type PolicySnapshot = (Vec<Block>, BTreeMap<AppPermission, bool>);

pub(crate) fn snapshot(uid: u32, app: &str) -> Result<PolicySnapshot, String> {
    Ok((blocks(uid, app)?, coarse_choices(uid, app)?))
}

pub fn revoke(uid: u32, app: &str, cap: Cap) -> Result<Block, String> {
    if !supported(cap.verb) {
        return Err("this permission requires containment of direct resources and cannot yet be managed".into());
    }
    if let Some(perm) = AppPermission::from_verb_scope(cap.verb, &cap.scope) {
        let _ = set_coarse_permission(uid, app, perm, false);
    }
    super::generations::block_app_cap(uid, app, cap)
}

/// What an App keeps when one permission is refused: what every App has, such as
/// its own folder, and what its other permissions allow.
fn kept_caps(uid: u32, app: &str, choices: &BTreeMap<AppPermission, bool>) -> CapSet {
    let Ok(home) = crate::paths::verified_home_for_uid(uid) else {
        return CapSet::new();
    };
    let mut kept = crate::caps::always_allowed_caps(app, &home);
    for (permission, _) in choices.iter().filter(|(_, allowed)| **allowed) {
        kept.extend(permission.expand_caps(&home));
    }
    kept
}

pub fn require(uid: u32, app: &str, caps: &CapSet) -> Result<(), String> {
    let choices = coarse_choices(uid, app)?;
    let kept = kept_caps(uid, app, &choices);
    for (perm, &allowed) in &choices {
        if !allowed {
            let rep = perm.representative_cap();
            if caps
                .iter()
                .filter(|cap| !kept.covers(cap))
                .any(|cap| AppPermission::from_verb_scope(cap.verb, &cap.scope) == Some(*perm) || rep.covers(cap))
            {
                return Err(format!(
                    "App `{app}` permission `{}` ({}) is revoked; enable it in Settings › Privacy & Security",
                    perm.as_str(),
                    perm.label().en()
                ));
            }
        }
    }
    for block in blocks(uid, app)? {
        // A switch turned on since then replaces the older refusal.
        let turned_on = AppPermission::from_verb_scope(block.cap.verb, &block.cap.scope)
            .is_some_and(|perm| choices.get(&perm) == Some(&true));
        if !turned_on
            && caps
                .iter()
                .any(|cap| block.cap.covers(cap) || cap.covers(&block.cap))
            && !block.enabled(uid, app)?
        {
            return Err(format!(
                "App `{app}` permission {} {} is revoked; request restoration in Settings",
                block.cap.verb, block.cap.scope
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/approvals/app_policy.rs"
    ));
}
