//! Owner/App policy stored with the existing root-owned approval generations.
//! Restoration removes a deny gate, never the manifest or launcher's ceiling.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::caps::{Cap, CapSet, Verb};

pub const SESSION_PREFIX: &str = "app-permission:";
pub const COARSE_SESSION_PREFIX: &str = "app-coarse:";

use crate::apps::permission_review::{PermissionReview, RequestedPermission};
use crate::caps::{AppPermission, PermissionTier, Scope, ScopeBinding};
use crate::provenance::{Ceiling, runtime::PackageRef};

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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct OwnerCoarseStore {
    #[serde(default)]
    apps: BTreeMap<String, BTreeMap<String, bool>>,
    #[serde(default)]
    background_notified: Vec<String>,
}

fn coarse_store_path(owner: u32) -> std::path::PathBuf {
    super::approved_dir()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("/var/lib/yuos/approvals"))
        .join("coarse_permissions")
        .join(format!("{owner}.json"))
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

pub(super) fn record_coarse_prompt_decision_locked(resolved: &super::Resolved) {
    if let Some((uid, app_id, perm)) = parse_coarse_prompt_session(&resolved.request.session) {
        let allowed = resolved.decision.outcome == super::Outcome::Approved;
        let _ = set_coarse_permission_locked(uid, app_id, perm, allowed);
    }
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
    if crate::yuosd::authority::is_official_app_id(app_id) {
        return Ok(CoarsePermissionState::Granted);
    }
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

fn choice_key(owner: u32, package: &PackageRef) -> Option<String> {
    let publisher = package.publisher_key_id.as_deref()?;
    Some(format!("{owner}/{}/{}/{publisher}", package.id, package.tier))
}

pub(crate) fn choices(owner: u32, package: &PackageRef) -> Result<Choices, String> {
    choice_key(owner, package).map_or_else(|| Ok(Choices::new()), |key| super::generations::app_choices(&key))
}

pub(crate) fn set_choice(
    owner: u32, package: &PackageRef, id: String, cap: Cap, allowed: bool,
) -> Result<(), String> {
    let key = choice_key(owner, package).ok_or("lasting App permissions require a verified publisher")?;
    super::ensure_dirs().map_err(|error| error.to_string())?;
    crate::filelock::with_exclusive_path_lock(&super::grant_lock_path(), || {
        super::generations::write_app_choice(&key, owner, &package.id, id, cap, allowed)
    })
}

impl RequestedPermission {
    pub(crate) fn decision_id(&self) -> Result<String, String> {
        let uses: Vec<_> = self.uses.iter().map(|usage| (&usage.entry, usage.optional)).collect();
        let bytes = serde_json::to_vec(&(self.verb, &self.scope, &self.resolved_scope, &self.when, uses))
            .map_err(|error| error.to_string())?;
        Ok(crate::crypto::sha256_hex(&bytes))
    }

    pub(crate) fn persistent_cap(&self, ceiling: &Ceiling) -> Option<Cap> {
        // Dynamic scopes, credential access, OS administration and delegating
        // effects retain their independent invocation-specific authorization.
        // So do a third-party App's system permissions: an administrator
        // approves each use.
        if self.when.is_some()
            || !self.uses.iter().any(|usage| usage.entry == "gui" || usage.entry.starts_with("gui:"))
            || !matches!(self.verb,
            Verb::FS_META | Verb::SYS_OBSERVE | Verb::UI_NOTIFY
            | Verb::UI_ACCESSIBILITY | Verb::DEVICE_AUDIO | Verb::DEVICE_MICROPHONE
            | Verb::DEVICE_MEDIA_ROUTE | Verb::DEVICE_BLUETOOTH | Verb::DEVICE_CAMERA
            | Verb::DEVICE_DISPLAY | Verb::DESKTOP_CAPTURE | Verb::DESKTOP_MEDIA_OBSERVE
            | Verb::DESKTOP_MEDIA_CONTROL | Verb::DEVICE_LOCATION | Verb::DEVICE_PRINTER)
        {
            return None;
        }
        let scope = match &self.scope {
            ScopeBinding::Fixed { scope } if self.verb != Verb::FS_META => scope.clone(),
            ScopeBinding::OwnerPath { .. } if self.verb == Verb::FS_META => self.resolved_scope.clone()?,
            _ => return None,
        };
        if matches!(&scope, Scope::Name(name) | Scope::Host(name) if name.contains(['*', '?', '[', ']', '{', '}'])) {
            return None;
        }
        if matches!(&scope, Scope::Wild)
            && crate::caps::catalog::lookup(self.verb)?.scope_kind != crate::caps::ScopeKind::None
        {
            return None;
        }
        let (cap, _) = super::canonical_capability(self.verb, scope).ok()?;
        (ceiling.allows_cap(&cap) && !ceiling.requires_administrator(&cap)).then_some(cap)
    }
}

#[derive(Default)]
pub(crate) struct InstalledPolicy {
    allowed: CapSet,
    denied: CapSet,
}

impl InstalledPolicy {
    pub(crate) fn from_app(owner: u32, app: &crate::apps::App, home: &std::path::Path) -> Result<Self, String> {
        Self::from_package(owner, app.require_verified()?, &app.manifest, home)
    }

    pub(crate) fn from_package(
        owner: u32, package: &crate::provenance::VerifiedPackage, manifest: &crate::caps::Manifest,
        home: &std::path::Path,
    ) -> Result<Self, String> {
        let decisions = super::system_review::permission_choices(owner, &PackageRef::of(package))?;
        let mut policy = Self::default();
        if decisions.is_empty() {
            return Ok(policy);
        }
        let mut review = PermissionReview::from_manifest(manifest)?;
        review.resolve_owner_paths(&crate::caps::args::PathContext { home: home.to_path_buf(), cwd: None })?;
        let ceiling = package.ceiling();
        let system_desktop = package.source().is_system_desktop();
        let mut legacy_denials = Vec::new();
        for permission in review.permissions {
            if let (Some(allowed), Some(cap)) =
                (decisions.get(&permission.decision_id()?), permission.persistent_cap(&ceiling))
            {
                if *allowed { policy.allowed.insert(cap); }
                else if system_desktop && supported(cap.verb) { legacy_denials.push(cap); }
                else { policy.denied.insert(cap); }
            }
        }
        super::generations::ensure_legacy_desktop_blocks(owner, legacy_denials)?;
        Ok(policy)
    }

    pub(crate) fn allows(&self, cap: &Cap) -> bool {
        self.allowed.iter().any(|allowed| allowed == cap) && !self.denies(cap)
    }

    pub(crate) fn denies(&self, cap: &Cap) -> bool {
        self.denied.iter().any(|denied| denied.covers(cap) || cap.covers(denied))
    }

    pub(crate) fn require(&self, caps: &CapSet) -> Result<(), String> {
        let _ = caps;
        Ok(())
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
        return Err(
            "App permission request is stale or does not match the owner/App policy".into(),
        );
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

pub fn revoke(uid: u32, app: &str, cap: Cap) -> Result<Block, String> {
    if !supported(cap.verb) {
        return Err("this permission requires containment of direct resources and cannot yet be managed".into());
    }
    if let Some(perm) = AppPermission::from_verb_scope(cap.verb, &cap.scope) {
        let _ = set_coarse_permission(uid, app, perm, false);
    }
    super::generations::block_app_cap(uid, app, cap)
}

pub fn require(uid: u32, app: &str, caps: &CapSet) -> Result<(), String> {
    if crate::yuosd::authority::is_official_app_id(app) {
        return Ok(());
    }
    let choices = coarse_choices(uid, app)?;
    for (perm, &allowed) in &choices {
        if !allowed {
            let rep = perm.representative_cap();
            if caps
                .iter()
                .any(|cap| AppPermission::from_verb_scope(cap.verb, &cap.scope) == Some(*perm) || rep.covers(cap))
            {
                return Err(format!(
                    "App `{app}` permission `{}` ({}) is revoked; enable it in Settings › Privacy & Security",
                    perm.as_str(),
                    perm.label()
                ));
            }
        }
    }
    for block in blocks(uid, app)? {
        if caps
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
