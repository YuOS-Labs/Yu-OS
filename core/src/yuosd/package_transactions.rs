//! Retained Root package work. Acceptance is not an installed-state receipt.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::caps::{Cap, Scope, Verb};
use crate::proc::SessionInfo;

use super::app_store;
use super::authority::{Authorized, Decision, Issuer};
use super::client_identity::ClientIdentity;
use super::protocol::BrokerError;
use super::state::DaemonState;

mod backend;
mod impact;
mod retention;
pub(super) use retention::maintain_history;
pub(super) use backend::{check_components, retire_request as retire_component};
pub(super) use backend::{Roots, built_in, removal_roots};
#[cfg(test)]
pub(crate) use backend::check_hook_fixture;
#[cfg(test)]
pub(crate) use impact::dependency_fixture;

const ROOT: &str = "/var/lib/yuos/package-transactions";
const SCHEMA: u32 = 1;
/// Finished requests that stay listed.
const HISTORY: usize = 200;
static ACCEPT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Operation {
    Install {
        package: String,
    },
    InstallPackages {
        packages: Vec<String>,
    },
    EnsurePackages {
        packages: Vec<String>,
    },
    RemovePackages {
        packages: Vec<String>,
    },
    PurgePackages {
        packages: Vec<String>,
    },
    UpgradePackages {
        packages: Vec<String>,
    },
    InstallVersion {
        package: String,
        version: String,
    },
    InstallRelease {
        package: String,
        version: String,
    },
    Flatpak {
        install: bool,
        target: super::packages::flatpak::Target,
    },
    Remove {
        package: String,
    },
    Purge {
        package: String,
    },
    Upgrade {
        package: String,
    },
    UpgradeAll,
    Restore {
        package: String,
        previous_version: Option<String>,
        was_held: bool,
        mutation_session: String,
        mutation_seq: u64,
    },
}

impl Operation {
    pub(crate) fn install_packages(mut packages: Vec<String>) -> Result<Self, String> {
        packages.sort();
        packages.dedup();
        if packages.is_empty() || packages.len() > 128 {
            return Err("A package transaction requires 1..128 package names".into());
        }
        for package in &packages {
            super::packages::validate_package_name(package)?;
        }
        Ok(Self::InstallPackages { packages })
    }

    pub(crate) fn ensure_packages(packages: Vec<String>) -> Result<Self, String> {
        match Self::install_packages(packages)? {
            Self::InstallPackages { packages } => Ok(Self::EnsurePackages { packages }),
            _ => unreachable!(),
        }
    }

    pub(crate) fn from_action(
        action: &str,
        package: Option<&str>,
        version: Option<&str>,
    ) -> Result<Self, String> {
        let package = || {
            package
                .map(str::to_string)
                .ok_or("Missing package".to_string())
        };
        match action {
            "install" => Ok(Self::Install {
                package: package()?,
            }),
            "install-version" => Ok(Self::InstallVersion {
                package: package()?,
                version: version.ok_or("Missing package version")?.to_string(),
            }),
            "remove" => Ok(Self::Remove {
                package: package()?,
            }),
            "purge" => Ok(Self::Purge {
                package: package()?,
            }),
            "upgrade" => Ok(Self::Upgrade {
                package: package()?,
            }),
            "upgrade-all" => Ok(Self::UpgradeAll),
            _ => Err("This is not a payload-mutating package operation".into()),
        }
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(package) = self.package() {
            super::packages::validate_package_name(package)?;
        }
        match self {
            Self::InstallPackages { packages } | Self::EnsurePackages { packages } | Self::RemovePackages { packages }
            | Self::PurgePackages { packages } | Self::UpgradePackages { packages } => {
                let canonical = Self::install_packages(packages.clone())?;
                if canonical.packages() != self.packages() {
                    return Err("The package set is not canonical".into());
                }
                Ok(())
            }
            Self::InstallVersion { version, .. } => super::packages::validate_version(version),
            Self::InstallRelease { package, version } => {
                if !crate::apps::store::app_package_name(package) {
                    return Err("This operation requires an official Yu OS App package".into());
                }
                super::packages::validate_version(version)
            }
            Self::Flatpak { target, .. } => target.validate(),
            Self::Restore {
                previous_version,
                mutation_session,
                ..
            } => {
                mutation_session
                    .parse::<crate::session::SessionId>()
                    .map_err(|error| error.to_string())?;
                if let Some(version) = previous_version {
                    super::packages::validate_version(version)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn package(&self) -> Option<&str> {
        match self {
            Self::Install { package }
            | Self::InstallVersion { package, .. }
            | Self::InstallRelease { package, .. }
            | Self::Remove { package }
            | Self::Purge { package }
            | Self::Upgrade { package }
            | Self::Restore { package, .. } => Some(package),
            Self::InstallPackages { .. } | Self::EnsurePackages { .. } | Self::RemovePackages { .. }
            | Self::PurgePackages { .. } | Self::UpgradePackages { .. } | Self::UpgradeAll => None,
            Self::Flatpak { .. } => None,
        }
    }

    fn required_caps(&self) -> Vec<Cap> {
        if let Self::Flatpak { target, .. } = self {
            return vec![target.capability()];
        }
        if let Self::InstallPackages { packages } | Self::EnsurePackages { packages } | Self::RemovePackages { packages }
            | Self::PurgePackages { packages } | Self::UpgradePackages { packages } = self {
            return packages
                .iter()
                .map(|package| Cap::new(Verb::SYS_PACKAGE, Scope::name(package)))
                .collect();
        }
        vec![Cap::new(
            Verb::SYS_PACKAGE,
            self.package().map(Scope::name).unwrap_or(Scope::Wild),
        )]
    }

    fn removes(&self) -> bool {
        matches!(
            self,
            Self::Remove { .. } | Self::RemovePackages { .. } | Self::Purge { .. }
                | Self::PurgePackages { .. }
        )
    }

    /// Uninstalls Apps and nothing else.
    fn removes_apps(&self) -> bool {
        self.removes() && self.packages().into_iter().all(crate::apps::store::app_package_name)
    }

    /// Uninstalls at least one App, so an installed snapshot may be the target.
    fn removes_any_app(&self) -> bool {
        self.removes()
            && self.packages().into_iter().any(crate::apps::store::app_package_name)
    }

    fn packages(&self) -> Vec<&str> {
        match self {
            Self::InstallPackages { packages } | Self::EnsurePackages { packages } | Self::RemovePackages { packages }
            | Self::PurgePackages { packages } | Self::UpgradePackages { packages } =>
                packages.iter().map(String::as_str).collect(),
            _ => self.package().into_iter().collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Accepted,
    Planning,
    AwaitingAppConfirmation,
    Retiring,
    CleanupPending,
    Dispatching,
    Indeterminate,
    Applied,
    NotApplied,
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    schema_version: u32,
    request_id: String,
    invocation_id: String,
    invocation_binding: String,
    owner_uid: u32,
    session_id: String,
    app_id: Option<String>,
    grant_ref: String,
    operation: Operation,
    phase: Phase,
    accepted_at: String,
    affected_apps: Vec<String>,
    impact: Option<impact::Impact>,
    cleanup_started: bool,
    cleanup_confirmed: bool,
    cleanup_inflight: Option<String>,
    retired_apps: Vec<String>,
    children: Vec<Child>,
    plan: Option<backend::Plan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flatpak_plan: Option<super::packages::flatpak::Plan>,
    rollback: Option<Value>,
    completion: Option<Value>,
    error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Child {
    pid: u32,
    start: u64,
    ended: bool,
    #[serde(default)]
    exit_code: Option<i32>,
}

pub(crate) struct AcceptedInvocation<'a>(&'a Record);

impl AcceptedInvocation<'_> {
    pub(crate) fn check(&self, authority: &Decision) -> Result<(), String> {
        let record = self.0;
        if authority.owner_uid() != record.owner_uid
            || authority.session_id() != Some(record.session_id.as_str())
            || authority.grant_ref().as_str() != record.grant_ref
        {
            return Err(
                "The accepted package invocation belongs to different Root authority".into(),
            );
        }
        Ok(())
    }
}

fn active() -> &'static Mutex<HashSet<String>> {
    static ACTIVE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

struct Controller(String);

impl Drop for Controller {
    fn drop(&mut self) {
        if let Ok(mut active) = active().lock() {
            active.remove(&self.0);
        }
    }
}

fn initialize() -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 {
        return Err("Package transactions require the Root broker".into());
    }
    app_store::secure_directory(Path::new(ROOT), 0o700)?;
    app_store::secure_directory(&Path::new(ROOT).join("requests"), 0o700)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn path(id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Invalid Root package request identity".into());
    }
    Ok(Path::new(ROOT).join("requests").join(format!("{id}.json")))
}

fn read(id: &str) -> Result<Record, String> {
    let record: Record = app_store::read_json(&path(id)?)?;
    if record.schema_version != SCHEMA
        || record.request_id != id
        || !valid_id(&record.invocation_id)
        || record.invocation_binding.len() != 64
        || record.session_id.is_empty()
        || record.grant_ref.is_empty()
    {
        return Err("Invalid protected package transaction binding".into());
    }
    record.operation.validate()?;
    Ok(record)
}

fn records() -> Result<Vec<Record>, String> {
    match std::fs::symlink_metadata(ROOT) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
        Ok(_) => {}
    }
    let metadata = crate::provenance::fsec::require_secure_location(Path::new(ROOT), &[0])
        .map_err(|error| error.to_string())?;
    if !metadata.is_dir {
        return Err("Package transaction state is not a protected directory".into());
    }
    let mut result = Vec::new();
    for entry in
        std::fs::read_dir(Path::new(ROOT).join("requests")).map_err(|error| error.to_string())?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let file = entry.path();
        // `save` stages a record beside the published ones.
        if file.extension() != Some(std::ffi::OsStr::new("json")) {
            continue;
        }
        let id = file
            .file_stem()
            .and_then(|value| value.to_str())
            .ok_or("Invalid protected package transaction file")?;
        if file != path(id)? {
            return Err("Unexpected file in protected package transaction state".into());
        }
        match read(id) {
            Ok(record) => result.push(record),
            Err(error) => {
                // read_json erases the I/O error kind. Only skip an entry that
                // disappeared during enumeration, never a broken record still present.
                if matches!(std::fs::symlink_metadata(&file), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                    continue;
                }
                return Err(error);
            }
        }
    }
    Ok(result)
}

fn save(record: &Record) -> Result<(), String> {
    app_store::write_json(&path(&record.request_id)?, record)
}

fn running() -> Result<HashSet<String>, String> {
    active()
        .lock()
        .map(|running| running.clone())
        .map_err(|_| "Root package controller registry is unavailable".into())
}

/// Whether a running request is stopping or changing this App. Once the
/// request ends, however it ends, the App can start again.
pub(crate) fn pending(app: &str) -> Result<bool, String> {
    for id in running()? {
        let record = read(&id)?;
        if matches!(record.phase, Phase::Retiring | Phase::CleanupPending | Phase::Dispatching)
            && record.affected_apps.iter().any(|id| id == app)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn owns(id: &str) -> Result<bool, String> {
    match std::fs::symlink_metadata(path(id)?) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
        Ok(_) => {
            read(id)?;
            Ok(true)
        }
    }
}

pub(crate) fn apt_started(id: &str, pid: u32, start: u64) -> Result<(), String> {
    let mut record = read(id)?;
    if record.phase != Phase::Dispatching
        || !record.cleanup_confirmed
        || record.children.len() >= 2
        || record.children.iter().any(|child| !child.ended)
    {
        return Err("The Root package child has no checked dispatch custody".into());
    }
    record.children.push(Child {
        pid,
        start,
        ended: false,
        exit_code: None,
    });
    save(&record)
}

pub(crate) fn apt_finished(id: &str, pid: u32, start: u64, exit_code: i32) -> Result<(), String> {
    let mut record = read(id)?;
    let child = record
        .children
        .iter_mut()
        .find(|child| child.pid == pid && child.start == start)
        .ok_or("Root package child completion does not match its retained identity")?;
    if record.phase != Phase::Dispatching || child.ended {
        return Err("Root package child completion cannot be replayed".into());
    }
    child.ended = true;
    child.exit_code = Some(exit_code);
    save(&record)
}

fn completed_children(record: &Record) -> Result<(), String> {
    if record.flatpak_plan.is_some() {
        return match record.children.as_slice() {
            [child] if child.ended && child.exit_code == Some(0) => Ok(()),
            _ => Err("Successful Flatpak process completion is unconfirmed".into()),
        };
    }
    let plan = record
        .plan
        .as_ref()
        .ok_or("Missing protected package plan")?;
    let expected = usize::from(plan.payload_effects())
        + usize::from(matches!(record.operation, Operation::Restore { .. }));
    if record.children.len() != expected
        || record
            .children
            .iter()
            .any(|child| !child.ended || child.exit_code != Some(0))
    {
        return Err("Successful Root package child completion is unconfirmed; registry absence or installed versions cannot replace it".into());
    }
    Ok(())
}

fn flatpak_not_dispatched(record: &Record) -> bool {
    record.flatpak_plan.is_some()
        && (record.children.is_empty() || matches!(record.children.as_slice(),
            [child] if child.ended && child.exit_code == Some(super::packages::flatpak::NOT_DISPATCHED)))
}

/// Whether this request may have left the component record unfinished. `execute` saves both
/// facts before it first touches that record. An `Applied` request has already finished it,
/// and `withdraw_components` removes the App baseline once it has. `NotApplied` after a
/// dispatch only occurs in requests older than the component record.
fn reached_components(record: &Record) -> bool {
    record.phase != Phase::Applied
        && (record.phase != Phase::NotApplied || no_dispatch_evidence(record))
        && record.cleanup_confirmed
        && record
            .plan
            .as_ref()
            .is_some_and(|plan| plan.installs_components() && plan.apps_captured())
}

/// The phases saved before `Dispatching`, which is always durable before APT starts.
fn before_dispatch(phase: Phase) -> bool {
    matches!(
        phase,
        Phase::Accepted
            | Phase::Planning
            | Phase::AwaitingAppConfirmation
            | Phase::Retiring
            | Phase::CleanupPending
    )
}

/// Whether nothing saved contradicts that no package payload was dispatched. This only
/// supports a phase that already says so; it proves nothing for a dispatched request.
fn no_dispatch_evidence(record: &Record) -> bool {
    record.children.is_empty()
        && record
            .plan
            .as_ref()
            .is_none_or(|plan| !plan.delivery.hook_consumed)
}

/// Restores the component marks from before this request, which never dispatched its
/// packages. The caller holds `PUBLICATION` and `apt::TRANSACTION`, and read `record`
/// under them. Returns whether `record` changed and must be saved: it then no longer
/// counts as unfinished. It changes only after the component record is durably settled, so
/// a power loss cannot bring back an entry that no request accounts for. If that save
/// fails, the next recovery repeats this without writing the component record again.
fn withdraw_components(record: &mut Record) -> Result<bool, String> {
    if !reached_components(record) {
        return Ok(false);
    }
    if !(before_dispatch(record.phase) || record.phase == Phase::NotApplied)
        || !no_dispatch_evidence(record)
    {
        return Err("The component installation is not proven undispatched".into());
    }
    backend::settle_components(&record.request_id, true)?;
    if let Some(plan) = &mut record.plan {
        plan.forget_apps();
    }
    Ok(true)
}

fn receipt(record: &Record) -> Value {
    json!({
        "status": "accepted",
        "accepted": true,
        "request_id": record.request_id,
        "invocation_id": record.invocation_id,
        "completion": "query_required",
    })
}

fn projection(record: &Record) -> Value {
    let reviews = record
        .plan
        .as_ref()
        .filter(|plan| !plan.official_store)
        .map(|plan| {
            plan.delivery.reviews
                .iter()
                .map(|review| json!({"app_id": review.app_id, "review_id": review.review_id}))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "request_id": record.request_id,
        "invocation_id": record.invocation_id,
        "session": record.session_id,
        "app_id": record.app_id,
        "operation": record.operation,
        "phase": record.phase,
        "accepted_at": record.accepted_at,
        "affected_apps": record.affected_apps,
        "app_reviews": reviews,
        "plan": record.plan.as_ref().map(backend::Plan::summary),
        "impact": record.impact.as_ref().map(impact::Impact::summary),
        "checked_retired_apps": record.retired_apps,
        "rollback": record.rollback,
        "completion": record.completion,
        "error": record.error,
        "download": (record.phase == Phase::Planning)
            .then(|| {
                app_store::snapshot::download_progress(&record.request_id)
                    .or_else(|| backend::download_progress(&record.request_id))
            })
            .flatten(),
    })
}

fn owner_record(id: &str, owner: u32) -> Result<Record, BrokerError> {
    let record = read(id).map_err(BrokerError::authorization)?;
    if record.owner_uid != owner {
        return Err(BrokerError::authorization(
            "No package request belongs to this peer",
        ));
    }
    Ok(record)
}

/// Like an app store, every account may install and update Apps. Any other
/// package change needs an administrator.
async fn authorize_owner(client: &ClientIdentity, operation: &Operation) -> Result<(), String> {
    let app = |package: &String| crate::apps::store::app_package_name(package);
    let only_apps = match operation {
        Operation::Install { package }
        | Operation::InstallRelease { package, .. }
        | Operation::Upgrade { package } => app(package),
        Operation::InstallPackages { packages } | Operation::UpgradePackages { packages } => {
            packages.iter().all(app)
        }
        Operation::Flatpak { .. } => true,
        _ => false,
    };
    if only_apps {
        return Ok(());
    }
    super::administrator::authorize(client.require_uid()?, super::administrator::Change::Software)
        .await
}

pub(crate) async fn accept(
    state: &DaemonState,
    client: &ClientIdentity,
    authority: &Decision,
    operation: Operation,
    invocation: Option<&str>,
) -> Result<Value, app_store::Refused> {
    authorize_owner(client, &operation).await?;
    let _accept = ACCEPT.lock().await;
    accept_locked(state, client, authority, operation, invocation, None, None)
}

/// The admission `operation` needs, for a caller that must have it before it consumes a
/// one-time confirmation. Flatpak uses neither package lock and needs none.
pub(crate) fn admit(
    operation: &Operation,
) -> Result<Option<app_store::PackageRequest>, app_store::ComponentCheckBusy> {
    if matches!(operation, Operation::Flatpak { .. }) {
        return Ok(None);
    }
    app_store::admit_package_request().map(Some)
}

pub(crate) async fn accept_gui(
    state: &DaemonState, client: &ClientIdentity, authority: &Decision,
    operation: Operation, invocation: &str, flatpak_plan: Option<super::packages::flatpak::Plan>,
    admission: Option<app_store::PackageRequest>,
) -> Result<Value, app_store::Refused> {
    authorize_owner(client, &operation).await?;
    let _accept = ACCEPT.lock().await;
    accept_locked(state, client, authority, operation, Some(invocation), flatpak_plan, admission)
}

pub(crate) fn accept_inverse(
    state: &DaemonState,
    client: &ClientIdentity,
    authority: &Decision,
    operation: Operation,
) -> Result<Value, app_store::Refused> {
    let _accept = ACCEPT
        .try_lock()
        .map_err(|_| "Root package acceptance is busy; no inverse was dispatched")?;
    let Operation::Restore {
        mutation_session,
        mutation_seq,
        ..
    } = &operation
    else {
        return Err("The rollback adapter accepts only a recorded package inverse".into());
    };
    let invocation = crate::crypto::sha256_hex(
        format!("package-inverse:{mutation_session}:{mutation_seq}").as_bytes(),
    );
    accept_locked(state, client, authority, operation, Some(&invocation[..32]), None, None)
}

fn accept_locked(
    state: &DaemonState,
    client: &ClientIdentity,
    authority: &Decision,
    operation: Operation,
    invocation: Option<&str>,
    flatpak_plan: Option<super::packages::flatpak::Plan>,
    admission: Option<app_store::PackageRequest>,
) -> Result<Value, app_store::Refused> {
    initialize()?;
    operation.validate()?;
    if matches!(&operation, Operation::Flatpak { .. }) != flatpak_plan.is_some() {
        return Err("Flatpak requires a protected approval of its exact resolved plan".into());
    }
    let owner = client.require_uid()?;
    if authority.owner_uid() != owner {
        return Err("Package authority belongs to another owner".into());
    }
    let session = authority.session()?.clone();
    let official_store = authority.issuer() == Issuer::OfficialStore;
    if official_store && (authority.app_id() != Some("yuos-store")
        || !matches!(&operation, Operation::InstallRelease { .. }))
    {
        return Err("The Store click can install only an exact official release".into());
    }
    let invocation = invocation
        .ok_or("Payload requests require an invocation id from the retained package client")?;
    if !valid_id(invocation) {
        return Err("Invalid package invocation correlation".into());
    }
    let grant = authority.grant_ref().as_str();
    let binding = crate::crypto::sha256_hex(
        &serde_json::to_vec(&(owner, &session.session_id, grant, invocation))
            .map_err(|error| error.to_string())?,
    );
    let retained = records()?;
    if let Some(record) = retained.iter().find(|record| {
        official_store && record.owner_uid == owner
            && record.app_id.as_deref() == Some("yuos-store")
            && record.invocation_id == invocation
    }) {
        if record.operation != operation || record.session_id != session.session_id {
            return Err("The Store invocation already belongs to a different request".into());
        }
        let _authorized = authority.require_all(&operation.required_caps())?;
        return Ok(receipt(record));
    }
    if let Some(record) = retained
        .iter()
        .find(|record| record.invocation_binding == binding)
    {
        if record.operation != operation
            || record.owner_uid != owner
            || record.session_id != session.session_id
            || record.grant_ref != grant
        {
            return Err(
                "Package invocation correlation conflicts with its retained request".into(),
            );
        }
        // This is a read of an already accepted exact invocation, not a second spend.
        authority.acknowledge_package_acceptance(&AcceptedInvocation(record))?;
        return Ok(receipt(record));
    }
    if let Operation::Flatpak { target, .. } = &operation {
        let running = running()?;
        if retained.iter().any(|record| {
            matches!(&record.operation, Operation::Flatpak { target: other, .. }
                if other.scope == target.scope
                && (target.scope == super::packages::flatpak::Scope::System
                    || record.owner_uid == owner))
                && running.contains(&record.request_id)
        }) {
            return Err("Another Flatpak change is still running; try again when it ends".into());
        }
    }
    if let Operation::Restore {
        mutation_session,
        mutation_seq,
        ..
    } = &operation
    {
        if let Some(record) = retained.iter().find(|record| {
            record.phase != Phase::NotApplied
                && matches!(&record.operation,
                Operation::Restore { mutation_session: previous, mutation_seq: seq, .. }
                    if previous == mutation_session && seq == mutation_seq)
        }) {
            let hint = if record.owner_uid == owner {
                record.request_id.as_str()
            } else {
                "owned by another authenticated requester"
            };
            return Err(format!("This inverse already has a protected Root request ({hint}); inspect it instead of replaying").into());
        }
    }
    // The controller waits for the package locks after the client has its receipt, so
    // it is admitted here, before authority is spent or anything is recorded, and keeps
    // the admission until it ends. Flatpak uses neither lock. A caller that had to
    // consume a confirmation first brings the admission it took before doing so. An
    // invocation that was already accepted has returned above and needs none.
    let admission = match admission {
        Some(admission) => Some(admission),
        None => admit(&operation)?,
    };
    drop(retained);
    let authorized = authority.require_all(&operation.required_caps())?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let record = Record {
        schema_version: SCHEMA,
        request_id: id.clone(),
        invocation_id: invocation.into(),
        invocation_binding: binding,
        owner_uid: owner,
        session_id: session.session_id.clone(),
        app_id: authority.app_id().map(str::to_string),
        grant_ref: grant.to_string(),
        operation,
        phase: Phase::Accepted,
        accepted_at: chrono::Utc::now().to_rfc3339(),
        affected_apps: Vec::new(),
        impact: None,
        cleanup_started: false,
        cleanup_confirmed: false,
        cleanup_inflight: None,
        retired_apps: Vec::new(),
        children: Vec::new(),
        plan: None,
        flatpak_plan,
        rollback: None,
        completion: None,
        error: None,
    };
    save(&record)?;
    active()
        .lock()
        .map_err(|_| "Root package controller registry is unavailable")?
        .insert(id.clone());
    let response = receipt(&record);
    let state = state.clone();
    let client = client.clone();
    // Nothing from this task is awaited by the requesting App. Its normal accepted
    // result releases ordinary/GUI providers and the outer MCP slot before cleanup drains.
    tokio::spawn(async move {
        let _controller = Controller(id);
        let _admission = admission;
        let mut record = record;
        if let Err(error) = execute(&state, &client, &session, authorized, &mut record, official_store).await {
            let attempted = record.phase;
            record = match read(&record.request_id) {
                Ok(current) => current,
                Err(state_error) => {
                    tracing::error!(%state_error, %error, request = %record.request_id,
                        "Root package failure could not be recorded; protected evidence retained");
                    return;
                }
            };
            match record.phase {
                Phase::Applied if attempted == Phase::Applied => {
                    tracing::error!(%error, request = %record.request_id,
                        "Root package Applied record is readable but its durability is unconfirmed; success is not inferred and nothing is replayed");
                }
                Phase::Applied | Phase::NotApplied => {
                    tracing::error!(%error, request = %record.request_id,
                        "Root package failure followed a terminal record; protected evidence retained");
                }
                _ => {}
            }
            if let Err(error) = record_failure(&mut record, attempted, error, save) {
                tracing::error!(%error, request = %record.request_id,
                    "Root package outcome remains unconfirmed");
            }
        }
        if let Ok(downloads) = app_store::apt::directory(&record.request_id) {
            let _ = std::fs::remove_dir_all(downloads);
        }
    });
    Ok(response)
}

/// Record a controller failure on the re-read `current` record. `attempted` is
/// the in-memory phase the controller had reached before that read.
fn record_failure(
    current: &mut Record,
    attempted: Phase,
    error: String,
    persist: impl FnOnce(&Record) -> Result<(), String>,
) -> Result<(), String> {
    if matches!(current.phase, Phase::Applied | Phase::NotApplied) {
        // Terminal evidence is never rewritten; the caller logs the failure.
        return Ok(());
    }
    current.phase = if attempted == Phase::Applied {
        // The terminal write did not publish. Neither memory nor the older
        // record proves the outcome.
        Phase::Indeterminate
    } else if current.phase == Phase::Dispatching && flatpak_not_dispatched(current) {
        Phase::NotApplied
    } else if current.phase == Phase::Dispatching
        && before_dispatch(attempted)
        && (snapshot_request(current) || (reached_components(current) && no_dispatch_evidence(current)))
    {
        // Saving `Dispatching` failed after it became visible. This controller stopped
        // there, so APT was never started and the component marks can be restored.
        // A snapshot writer also stops here, before touching the installation.
        Phase::NotApplied
    } else if matches!(current.phase, Phase::Dispatching | Phase::Indeterminate) {
        Phase::Indeterminate
    } else if current.cleanup_inflight.is_some() && !current.cleanup_confirmed {
        Phase::CleanupPending
    } else {
        Phase::NotApplied
    };
    current.error = Some(error);
    persist(current)
}

async fn confirmations(record: &mut Record) -> Result<(), String> {
    let plan = record.plan.as_ref().ok_or("Missing protected package plan")?;
    if !plan.official_store {
        record.phase = Phase::AwaitingAppConfirmation;
        save(record)?;
    }
    backend::wait_for_reviews(record.owner_uid, plan).await
}

/// Records the component packages of the plan with `begin`, then publishes `Dispatching`
/// with `persist`, each once. Returns whether `begin` recorded any. After an error nothing
/// may be dispatched, though both the component record and `Dispatching` may already be
/// visible on disk. If components were recorded, `record` then keeps its earlier phase,
/// which tells `record_failure` that this controller never started APT.
async fn prepare_dispatch(
    record: &mut Record,
    begin: impl AsyncFnOnce(&str, &backend::Plan) -> Result<bool, String>,
    persist: impl FnOnce(&Record) -> Result<(), String>,
) -> Result<bool, String> {
    let plan = record
        .plan
        .as_ref()
        .ok_or("Missing protected package plan")?;
    if !record.cleanup_confirmed {
        return Err("Root App retirement is not confirmed".into());
    }
    let recorded = begin(&record.request_id, plan).await?;
    let previous = std::mem::replace(&mut record.phase, Phase::Dispatching);
    if let Err(error) = persist(record) {
        if recorded {
            record.phase = previous;
        }
        return Err(error);
    }
    Ok(recorded)
}

fn snapshot_request(record: &Record) -> bool {
    record.plan.is_none()
        && (matches!(record.operation, Operation::InstallRelease { .. })
            || record.operation.removes_any_app())
}

fn dispatch_snapshot(
    record: &mut Record,
    persist: impl FnOnce(&Record) -> Result<(), String>,
) -> Result<(), String> {
    if record.phase == Phase::Dispatching {
        return Ok(());
    }
    let previous = std::mem::replace(&mut record.phase, Phase::Dispatching);
    if let Err(error) = persist(record) {
        record.phase = previous;
        return Err(error);
    }
    Ok(())
}

fn begin_planning(record: &mut Record) -> Result<(), String> {
    backend::check_direct(&record.operation)?;
    record.phase = Phase::Planning;
    save(record)
}

async fn execute(
    state: &DaemonState,
    client: &ClientIdentity,
    session: &SessionInfo,
    authorized: Authorized,
    record: &mut Record,
    official_store: bool,
) -> Result<(), String> {
    if let Operation::Flatpak { target, .. } = record.operation.clone() {
        let home = client.require_home_dir()?;
        let plan = record.flatpak_plan.clone().ok_or("Missing protected Flatpak deployment review")?;
        record.rollback = Some(json!({"available": false, "note": "Flatpak recovery verifies the deployed commit without replaying the transaction."}));
        record.cleanup_confirmed = true;
        record.phase = Phase::Dispatching;
        save(record)?;
        let completion = super::packages::flatpak::apply(
            &authorized, &record.request_id, record.owner_uid, &home, &target, &plan,
        ).await?;
        *record = read(&record.request_id)?;
        completed_children(record)?;
        record.completion = Some(completion);
        record.phase = Phase::Applied;
        record.error = None;
        return save(record);
    }
    begin_planning(record)?;
    let snapshot = match record.operation.clone() {
        Operation::InstallRelease { package, version } => {
            let id = record.request_id.clone();
            Some(app_store::snapshot::install_release(
                state, &id, &package, &version, || dispatch_snapshot(record, save),
            ).await?)
        }
        operation if operation.removes_any_app() => {
            app_store::snapshot::remove_packages(
                state, &operation.packages(),
                matches!(operation, Operation::Purge { .. } | Operation::PurgePackages { .. }),
                || dispatch_snapshot(record, save),
            ).await?
        }
        _ => None,
    };
    if let Some(completion) = snapshot {
        record.cleanup_confirmed = true;
        record.completion = Some(completion);
        record.phase = Phase::Applied;
        record.error = None;
        return save(record);
    }
    let prepared =
        backend::prepare(record.owner_uid, &record.request_id, &record.operation, official_store).await?;
    record.plan = Some(prepared);
    save(record)?;
    confirmations(record).await?;
    let _publication = app_store::PUBLICATION.lock().await;
    record.impact =
        Some(impact::inspect(state, record.plan.as_ref().unwrap(), &record.request_id).await?);
    let transaction = app_store::apt::TRANSACTION.lock().await;
    backend::check_prepared(record.plan.as_ref().unwrap())?;
    let payload = record.plan.as_ref().unwrap().payload_effects();
    let removed = record.plan.as_ref().unwrap().actions.iter()
        .filter(|action| action.version.is_none() && crate::apps::store::app_package_name(&action.package))
        .map(|action| action.package.clone())
        .collect();
    let overlays = app_store::snapshot::plan_overlays(&record.request_id, removed).await?;
    let mut rollback = Vec::new();
    for package in record.operation.packages() {
        let before = super::packages::query_package_state(package).await?;
        if !matches!(
            record.operation,
            Operation::Purge { .. } | Operation::Restore { .. }
        ) {
            rollback.push(
                crate::paths::with_user_override(
                    record.owner_uid,
                    client.require_home_dir()?,
                    async {
                        serde_json::to_value(super::packages::prepare_rollback_record(
                            session, &before,
                        )?)
                        .map_err(|error| error.to_string())
                    },
                )
                .await?,
            );
        }
    }
    if !rollback.is_empty() {
        record.rollback = Some(if rollback.len() == 1 {
            rollback.remove(0)
        } else {
            json!(rollback)
        });
    } else if !matches!(record.operation, Operation::Restore { .. }) {
        record.rollback = Some(json!({
            "available": false,
            "note": if matches!(record.operation, Operation::Purge { .. }) {
                "Purge removes package configuration and requires a system snapshot for complete rollback."
            } else {
                "Global apt index and upgrade operations require a system snapshot for rollback."
            },
        }));
    }
    // Providers may already be queued on the APT mutex. They must drain without
    // this controller holding that mutex (or the dpkg lock) across retirement.
    drop(transaction);
    if payload {
        record.phase = Phase::Retiring;
        record.affected_apps = record.impact.as_ref().unwrap().affected_apps.clone();
        save(record)?;
    }
    for app in &record.affected_apps {
        if super::app_install::pending(app)? || app_store::delivery_pending(app)? {
            return Err(
                "Recover the pending checked App publication before package effects".into(),
            );
        }
    }
    for app in &record.affected_apps {
        let fence = std::sync::Arc::new(super::app_mutation::fence(app).await?);
        {
            let _gate = app_store::apt::TRANSACTION.lock().await;
            backend::check_prepared(record.plan.as_ref().unwrap())?;
        }
        record.cleanup_started = true;
        record.cleanup_inflight = Some(app.clone());
        save(record)?;
        app_store::retire_installed(state, app, fence.clone()).await?;
        record.cleanup_inflight = None;
        record.retired_apps.push(app.clone());
        save(record)?;
        // The persisted impact closes these admissions. Do not retain completed
        // writes while another owner's cleanup waits on a different App.
        drop(fence);
    }
    record.cleanup_confirmed = true;
    let _transaction = app_store::apt::TRANSACTION.lock().await;
    let delivery = if payload {
        Some(app_store::DeliveryLock::acquire_for_readonly_recovery()?)
    } else {
        None
    };
    if payload {
        backend::capture_apps(record.plan.as_mut().unwrap())?;
    }
    if record.plan.as_ref().unwrap().installs_components() {
        // From here on recovery must expect a component record. See `reached_components`.
        save(record)?;
    }
    backend::check_prepared(record.plan.as_ref().unwrap())?;
    let recorded = prepare_dispatch(record, backend::begin_components, save).await?;
    drop(delivery);
    backend::apply(
        &authorized,
        &record.request_id,
        &record.operation,
        record.plan.as_ref().unwrap(),
    )
    .await?;
    *record = read(&record.request_id)?;
    completed_children(record)?;
    backend::remove_leftovers(record.plan.as_ref().unwrap())?;
    let verified = backend::verify(&record.operation, record.plan.as_ref().unwrap()).await;
    let completion = app_store::snapshot::finish_overlays(verified, overlays).await?;
    if recorded {
        backend::finish_components(&record.request_id)?;
    }
    record.completion = Some(completion);
    record.phase = Phase::Applied;
    record.error = None;
    save(record)?;
    forget_uninstalled(&record.affected_apps);
    Ok(())
}

/// The Apps this transaction removed leave no permission choices behind.
fn forget_uninstalled(affected: &[String]) {
    if affected.is_empty() {
        return;
    }
    let installed = crate::apps::discover_all(&app_store::apps_root());
    for app in affected {
        if installed.verified.contains_key(app) || installed.quarantined.contains_key(app) {
            continue;
        }
        if let Err(error) = crate::approvals::app_policy::forget_app(app) {
            tracing::warn!(%app, %error, "could not clear an uninstalled App's permissions");
        }
    }
}

pub(crate) async fn status(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    if params.get("request_id").is_some_and(|id| !id.is_null())
        && params.get("invocation_id").is_some_and(|id| !id.is_null())
    {
        return Err(BrokerError::authorization(
            "Select one package request correlation",
        ));
    }
    if let Some(id) = params.get("request_id").and_then(Value::as_str) {
        return Ok(projection(&owner_record(id, owner)?));
    }
    let invocation = params.get("invocation_id").and_then(Value::as_str);
    if invocation.is_some_and(|id| !valid_id(id)) {
        return Err(BrokerError::authorization(
            "Invalid package invocation correlation",
        ));
    }
    Ok(
        json!({"transactions": records().map_err(BrokerError::unavailable)?
        .into_iter().filter(|record| record.owner_uid == owner
            && invocation.is_none_or(|id| record.invocation_id == id))
        .map(|record| projection(&record)).collect::<Vec<_>>()}),
    )
}

pub(crate) fn inverse_completion(
    client: &ClientIdentity,
    session: &crate::session::SessionId,
    seq: u64,
    package: &str,
    version: Option<&str>,
    held: bool,
) -> Result<Option<bool>, String> {
    let owner = client.require_uid()?;
    let expected = Operation::Restore {
        package: package.into(),
        previous_version: version.map(str::to_string),
        was_held: held,
        mutation_session: session.as_str().into(),
        mutation_seq: seq,
    };
    let matching = records()?
        .into_iter()
        .filter(|record| record.owner_uid == owner && record.operation == expected)
        .collect::<Vec<_>>();
    if matching.iter().any(|record| {
        record.phase == Phase::Applied
            && record.cleanup_confirmed
            && record
                .completion
                .as_ref()
                .and_then(|value| value.get("confirmed"))
                .and_then(Value::as_bool)
                == Some(true)
    }) {
        return Ok(Some(true));
    }
    if !matching.is_empty()
        && matching
            .iter()
            .all(|record| record.phase == Phase::NotApplied)
    {
        return Ok(Some(false));
    }
    Ok(None)
}

pub(crate) async fn recover(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let id = params
        .get("request_id")
        .and_then(Value::as_str)
        .ok_or_else(|| BrokerError::authorization("Missing Root package request identity"))?;
    let (record, admission) = begin_recovery(id, owner).await?;
    match admission {
        Some(admission) => recover_admitted(id, client, admission).await,
        // An active request only reports its state.
        None => Ok(projection(&record)),
    }
}

/// The admission a recovery needs. A request whose controller is still active only has
/// its state read, so it needs none and is never refused here. `active` must come from
/// the controller registry, never from a caller.
pub(crate) fn admit_recovery(
    active: bool,
) -> Result<Option<app_store::PackageRequest>, BrokerError> {
    if active {
        return Ok(None);
    }
    Ok(Some(app_store::admit_package_request()?))
}

/// Reads `owner`'s request and decides its admission in one step under the acceptance
/// lock, without waiting for a package lock.
async fn begin_recovery(
    id: &str,
    owner: u32,
) -> Result<(Record, Option<app_store::PackageRequest>), BrokerError> {
    let _accept = ACCEPT.lock().await;
    let record = owner_record(id, owner)?;
    let active = active()
        .lock()
        .map_err(|_| BrokerError::unavailable("Root controller registry is unavailable"))?
        .contains(id);
    Ok((record, admit_recovery(active)?))
}

/// For a caller that answers before the recovery ends. `None` means the request is still
/// active and there is nothing to recover. Otherwise the caller hands the admission to
/// `recover_admitted`, in a task of its own if it must not wait; until that ends the
/// background component check cannot start. A refusal reaches the caller here, before it
/// has started anything.
pub(crate) async fn admit_detached_recovery(
    id: &str,
    client: &ClientIdentity,
) -> Result<Option<app_store::PackageRequest>, BrokerError> {
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    Ok(begin_recovery(id, owner).await?.1)
}

/// Snapshots have no child or atomic batch receipt to verify after interruption.
fn recover_snapshot(record: &mut Record) -> bool {
    if !snapshot_request(record) {
        return false;
    }
    let (phase, message) = match record.phase {
        Phase::Accepted | Phase::Planning => (
            Phase::NotApplied,
            "Snapshot preparation ended before publication; no effect was replayed",
        ),
        Phase::Dispatching | Phase::Indeterminate => (
            Phase::Indeterminate,
            "Snapshot outcome is unconfirmed. Refresh the App list before trying again.",
        ),
        _ => return false,
    };
    record.phase = phase;
    record.error.get_or_insert_with(|| message.into());
    true
}

/// Recovers a request that was not active when `admission` was taken. It waits for the
/// package locks and then reads the request again.
pub(crate) async fn recover_admitted(
    id: &str,
    client: &ClientIdentity,
    admission: app_store::PackageRequest,
) -> Result<Value, BrokerError> {
    let owner = client.require_uid().map_err(BrokerError::authorization)?;
    let _admission = admission;
    let _publication = app_store::PUBLICATION.lock().await;
    let _transaction = app_store::apt::TRANSACTION.lock().await;
    // Another recovery may have finished this request while this one waited.
    let mut record = owner_record(id, owner)?;
    if recover_snapshot(&mut record) {
        save(&record).map_err(BrokerError::indeterminate)?;
        return Ok(projection(&record));
    }
    match record.phase {
        Phase::Applied => {}
        Phase::NotApplied => {
            if withdraw_components(&mut record).map_err(BrokerError::indeterminate)? {
                save(&record).map_err(BrokerError::indeterminate)?;
            }
        }
        Phase::Accepted
        | Phase::Planning
        | Phase::AwaitingAppConfirmation => {
            record.phase = Phase::NotApplied;
            record.error = Some(
                "Root preparation ended before payload dispatch; no effect was replayed".into(),
            );
            save(&record).map_err(BrokerError::indeterminate)?;
        }
        Phase::Retiring | Phase::CleanupPending => {
            if record.cleanup_inflight.is_none() {
                withdraw_components(&mut record).map_err(BrokerError::indeterminate)?;
                record.phase = Phase::NotApplied;
                record.error = Some(
                    "No App cleanup is unconfirmed and no package payload was dispatched; checked stops are listed separately; no effect was replayed"
                        .into(),
                );
                save(&record).map_err(BrokerError::indeterminate)?;
                return Ok(projection(&record));
            }
            return Err(BrokerError::indeterminate(
                "Root process/Host cleanup remains unconfirmed; read-only recovery cannot retire or infer missing custody",
            ));
        }
        Phase::Dispatching | Phase::Indeterminate if flatpak_not_dispatched(&record) => {
            record.phase = Phase::NotApplied;
            record.error = Some("Flatpak stopped before issuing a deployment; no effect was replayed".into());
            save(&record).map_err(BrokerError::indeterminate)?;
        }
        Phase::Dispatching | Phase::Indeterminate => {
            completed_children(&record).map_err(BrokerError::indeterminate)?;
            if let (Operation::Flatpak { target, .. }, Some(plan)) = (&record.operation, &record.flatpak_plan) {
                record.completion = Some(super::packages::flatpak::verify(
                    owner, &client.require_home_dir().map_err(BrokerError::authorization)?, target, plan,
                ).await.map_err(BrokerError::indeterminate)?);
                record.phase = Phase::Applied;
                record.error = None;
                save(&record).map_err(BrokerError::indeterminate)?;
                return Ok(projection(&record));
            }
            if !record.cleanup_confirmed {
                return Err(BrokerError::indeterminate(
                    "Root App retirement is not confirmed",
                ));
            }
            let _delivery = app_store::DeliveryLock::acquire_for_readonly_recovery()
                .map_err(BrokerError::indeterminate)?;
            let plan = record
                .plan
                .as_ref()
                .ok_or_else(|| BrokerError::indeterminate("Missing protected package plan"))?;
            record.completion = Some(
                backend::verify(&record.operation, plan)
                    .await
                    .map_err(BrokerError::indeterminate)?,
            );
            if reached_components(&record) {
                // Already finished if only the last save of this request failed. Either way
                // the component record is durable before `Applied` gives up this recovery.
                backend::settle_components(id, false).map_err(BrokerError::indeterminate)?;
            }
            record.phase = Phase::Applied;
            record.error = None;
            save(&record).map_err(BrokerError::indeterminate)?;
        }
    }
    Ok(projection(&record))
}

pub(crate) async fn hook(
    id: &str,
    lines: Vec<String>,
    proof: &app_store::apt::HookContext,
) -> Result<Value, BrokerError> {
    let _ = proof;
    let mut record = read(id).map_err(BrokerError::authorization)?;
    if record.phase != Phase::Dispatching || !record.cleanup_confirmed {
        return Err(BrokerError::authorization(
            "No checked Root package dispatch matches this hook",
        ));
    }
    let impact = record
        .impact
        .as_ref()
        .ok_or_else(|| BrokerError::authorization("Missing protected package impact"))?;
    impact::verify_static(
        impact,
        record
            .plan
            .as_ref()
            .ok_or_else(|| BrokerError::authorization("Missing Root package plan"))?,
        id,
    )
    .await
    .map_err(BrokerError::authorization)?;
    let plan = record
        .plan
        .as_mut()
        .ok_or_else(|| BrokerError::authorization("Missing Root package plan"))?;
    backend::gate(record.owner_uid, id, plan, &lines)
        .await
        .map_err(BrokerError::authorization)?;
    save(&record).map_err(BrokerError::indeterminate)?;
    Ok(json!({"proceed": true}))
}

#[cfg(test)]
mod failure_tests {
    include!("../../test/unit/yuosd/package_transactions/failure.rs");
}

#[cfg(test)]
mod dispatch_tests {
    include!("../../test/unit/yuosd/package_transactions/dispatch.rs");
}
