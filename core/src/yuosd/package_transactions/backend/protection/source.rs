//! Collects the current state of the protected components from this machine.
//!
//! `current` only reads the machine. `retire_request` checks who asks, gets the
//! administrator authorization, takes the package locks and then lets `retire_locked` save
//! the updated expectations; the locks are held through the entire read-change-save cycle. An
//! unreadable source is an error, never an empty observation.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use super::expectations::Profile;
use super::inventory::parse_inventory;
use super::manifest::{Component, read_manifest};
use super::profile::{Health, Mark, classify};
use super::profile_store::{Origin, Store};
use super::reconcile::{Snapshot, reconcile};
use super::rollback::read_rollback;
use super::startup::hold_locks;
use crate::yuosd::administrator::{self, Change};
use crate::yuosd::app_store::apt;
use crate::yuosd::client_identity::ClientIdentity;
use crate::yuosd::packages::query_package_owners;
use crate::yuosd::protocol::BrokerError;

/// Where packaging/deb/stage-component.sh puts `<package>.json`.
const MANIFESTS: &str = "/usr/lib/yuos/system-components.d";
/// The eight columns `package_transactions/impact.rs` requests.
const FORMAT: &str = "--showformat=${binary:Package}\\t${Version}\\t${Architecture}\\t${db:Status-Status}\\t${Depends}\\t${Pre-Depends}\\t${Provides}\\t${Multi-Arch}\\n";

/// The saved expectations brought up to date in memory with what dpkg reports now.
pub(crate) async fn current() -> Result<Snapshot, String> {
    collect(
        || Store::system().load(),
        || async {
            let args = vec!["--show".into(), FORMAT.into()];
            let output = apt::run("/usr/bin/dpkg-query", args, None, None).await?;
            Ok(output.stdout)
        },
        |path: PathBuf| async move { query_package_owners(&path).await },
        read_rollback,
        read_manifest,
    )
    .await
}

/// Private, so that only `current` and the tests choose the readers. Their errors can
/// quote what they read, so each is replaced by a fixed message.
async fn collect<Query, Owners>(
    load: impl FnOnce() -> Result<(Profile, Origin), String>,
    query: impl FnOnce() -> Query,
    mut owners: impl FnMut(PathBuf) -> Owners,
    history: impl FnOnce() -> Result<Vec<Component>, String>,
    mut manifest: impl FnMut(&str, &[String]) -> Result<Option<Component>, String>,
) -> Result<Snapshot, String>
where
    Query: Future<Output = Result<Vec<u8>, String>>,
    Owners: Future<Output = Result<Vec<String>, String>>,
{
    let fail = |reason: &str| format!("Cannot read system components: {reason}");

    let (saved, origin) = load().map_err(|_| fail("the saved expectations could not be read"))?;
    let data = query()
        .await
        .map_err(|_| fail("the dpkg inventory could not be read"))?;
    let providers = parse_inventory(&data).map_err(|_| fail("the dpkg inventory is not valid"))?;

    // `reconcile` is synchronous, so look up the owners it will need first.
    let mut owned = BTreeMap::new();
    for provider in providers {
        let (health, _) = classify(&[provider.status.as_str()], Mark::Never);
        if !matches!(health, Health::Ok | Health::Damaged) {
            continue;
        }
        let path = Path::new(MANIFESTS).join(format!("{}.json", provider.package));
        let names = owners(path)
            .await
            .map_err(|_| fail("the owner of a component manifest could not be read"))?;
        owned.insert(provider.package, names);
    }

    // Its errors never repeat what the readers returned.
    reconcile(&saved, origin, &data, history, |package| {
        let names = owned
            .get(package)
            .ok_or_else(|| fail("a component manifest has no owner lookup"))?;
        manifest(package, names)
    })
}

/// Why a component was not retired, or why nobody knows. The step that failed picks the
/// variant, so nothing is ever decided from the text of an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RetireError {
    NotSystemService,
    UnknownComponent,
    NotConfirmed,
    Locked,
    Unreadable,
    NotEligible,
    /// The only one that may follow a write.
    Unconfirmed,
}

impl RetireError {
    /// Fixed, because what the steps report can quote paths or package data.
    const fn message(self) -> &'static str {
        match self {
            Self::NotSystemService => {
                "Cannot retire a system component: only the system service may do it"
            }
            Self::UnknownComponent => {
                "Cannot retire a system component: it is not a system component"
            }
            Self::NotConfirmed => {
                "Cannot retire a system component: an administrator did not confirm it; nothing was saved"
            }
            Self::Locked => {
                "Cannot retire a system component: the package locks could not be held; nothing was saved"
            }
            Self::Unreadable => {
                "Cannot retire a system component: its current state could not be read; nothing was saved"
            }
            Self::NotEligible => {
                "Cannot retire a system component: it is not a finished removal; nothing was saved"
            }
            Self::Unconfirmed => {
                "The system component may already be retired: saving it was not confirmed; do not retry automatically"
            }
        }
    }
}

impl From<RetireError> for String {
    fn from(error: RetireError) -> Self {
        error.message().into()
    }
}

impl From<RetireError> for BrokerError {
    fn from(error: RetireError) -> Self {
        let message = error.message();
        match error {
            RetireError::NotSystemService => Self::unavailable(message),
            RetireError::UnknownComponent => {
                Self::execution(message).classified("component_unknown")
            }
            RetireError::NotConfirmed => {
                Self::authorization(message).classified("administrator_not_confirmed")
            }
            RetireError::Locked => Self::unavailable(message).classified("package_locks_not_held"),
            RetireError::Unreadable => {
                Self::unavailable(message).classified("component_state_unreadable")
            }
            RetireError::NotEligible => {
                Self::execution(message).classified("component_not_eligible")
            }
            RetireError::Unconfirmed => Self::indeterminate(message),
        }
    }
}

/// Records that an administrator retired `component`, which is already gone.
///
/// Internal step only. The caller must already have completed the real administrator
/// authorization for this exact change and must hold the protection lock around the whole
/// call: nothing here checks either, and no client state or flag can stand in for them.
/// It removes no package and no file.
///
/// Reads the machine once with `current`, refuses a component that is present, damaged,
/// unfinished or was never installed, and saves one complete profile once through
/// `Store::system`. A valid stored record changes only in the entry of `component`; if
/// there was none, the whole reconciled profile is saved.
///
/// `Ok` is the only proof that the component is retired. `Unreadable` and `NotEligible`
/// mean nothing was saved. `Unconfirmed` leaves the outcome unknown: `Store::save` can
/// fail after the record was replaced, so the retirement may already be visible and must
/// not be reported as not done. Nothing here retries.
async fn retire_locked(component: Component) -> Result<(), RetireError> {
    retire_checked(component, current, |profile| Store::system().save(profile)).await
}

/// The flow of `retire_locked`, with the reader and the saver chosen by it or by the tests.
async fn retire_checked<Read>(
    component: Component,
    read: impl FnOnce() -> Read,
    save: impl FnOnce(&Profile) -> Result<(), String>,
) -> Result<(), RetireError>
where
    Read: Future<Output = Result<Snapshot, String>>,
{
    let snapshot = read().await.map_err(|_| RetireError::Unreadable)?;
    // Decided from the provider states of that one read, never from a second one.
    let profile = snapshot
        .retire(component)
        .map_err(|_| RetireError::NotEligible)?;
    save(&profile).map_err(|_| RetireError::Unconfirmed)
}

/// `retire_checked` with its error as text, for the tests of that flow.
#[cfg(test)]
async fn retire_with<Read>(
    component: Component,
    read: impl FnOnce() -> Read,
    save: impl FnOnce(&Profile) -> Result<(), String>,
) -> Result<(), String>
where
    Read: Future<Output = Result<Snapshot, String>>,
{
    retire_checked(component, read, save)
        .await
        .map_err(String::from)
}

/// Records that an administrator retired the component `id`, which is already gone.
///
/// The handler of `system.component.retire`, which `yu lifecycle retire-component` sends,
/// reaches this after the broker has admitted the request. The broker also tries to open
/// a journal entry before the call and to write an audit record from the result, but
/// neither is guaranteed: the request still runs without a journal entry if one cannot be
/// written or an earlier attempt is unresolved, and a failed audit write is only logged.
///
/// `id` is exactly `core`, `base` or `desktop`. Nothing else the client sent is read: no
/// uid, flag, path or confirmation. `retire_peer` runs first and accepts only a direct
/// peer. A delegated identity carries two uids: `uid` is the task owner the broker
/// projected after its lease and session checks, and `execution_uid` is the isolated uid
/// the kernel reported for the host process. Neither may retire a component, and an
/// App-origin identity may not either. For a direct peer `uid` is the uid the kernel
/// reported, and it proves that account only: any process of that account looks the same,
/// so it is not evidence of a particular program, a person or a terminal. That uid is
/// confirmed once through `administrator::authorize`. Only then are the package locks
/// taken, without waiting, and held until `retire_locked` returns.
///
/// Runs only as root on Linux. Until the confirmation succeeds nothing on the machine is
/// read, and a refused confirmation or a busy or missing lock writes nothing. Nothing is
/// awaited for or retried. Every error is a fixed message.
///
/// `Ok` is the only proof that the component is retired. An indeterminate error does not
/// say that it is not: the save may already be visible, so nobody may report it as not
/// retired or repeat it blindly.
pub(in crate::yuosd) async fn retire_request(
    client: &ClientIdentity,
    id: &str,
) -> Result<(), BrokerError> {
    // Before the confirmation, the locks and every read. A refusal ends the call and
    // keeps its authorization class.
    let uid = retire_peer(client)?;
    if !cfg!(target_os = "linux") || unsafe { libc::geteuid() } != 0 {
        return Err(RetireError::NotSystemService.into());
    }
    retire_steps(
        id,
        || administrator::authorize(uid, Change::Software),
        hold_locks,
        retire_locked,
    )
    .await
    .map_err(BrokerError::from)
}

/// `retire_request` for a caller that needs only the message. It cannot tell an unknown
/// outcome from a refusal, so the broker route does not use it.
pub(super) async fn retire_component(client: &ClientIdentity, id: &str) -> Result<(), String> {
    retire_request(client, id)
        .await
        .map_err(|error| error.message)
}

/// The uid of a direct peer that may ask to retire a component.
///
/// Decided only from the identity the broker already verified. The uid must be known and
/// `app_official`, `extension_host` and `execution_uid` must all be absent: any of them,
/// whatever its value, marks a request made for an App or through a delegated host. It
/// does not identify the client program, read the terminal flag or apply an account
/// policy, and it never stands in for the administrator confirmation. Every refusal is
/// the same fixed message.
pub(in crate::yuosd) fn retire_peer(client: &ClientIdentity) -> Result<u32, BrokerError> {
    let direct = client.app_official.is_none()
        && client.extension_host.is_none()
        && client.execution_uid.is_none();
    match client.require_uid() {
        Ok(uid) if direct => Ok(uid),
        _ => Err(BrokerError::authorization(
            "Cannot retire a system component: only a direct local request may ask for it",
        )),
    }
}

/// Private, so that only `retire_request` and the tests choose the three steps. Each runs
/// at most once, in this order, and a failed step stops the rest.
async fn retire_steps<G, Authorize, Retire>(
    id: &str,
    authorize: impl FnOnce() -> Authorize,
    lock: impl FnOnce() -> Result<G, String>,
    retire: impl FnOnce(Component) -> Retire,
) -> Result<(), RetireError>
where
    Authorize: Future<Output = Result<(), String>>,
    Retire: Future<Output = Result<(), RetireError>>,
{
    // The labels packaging/deb/stage-component.sh writes, and nothing close to them.
    let component = match id {
        "core" => Component::Core,
        "base" => Component::Base,
        "desktop" => Component::Desktop,
        _ => return Err(RetireError::UnknownComponent),
    };
    authorize().await.map_err(|_| RetireError::NotConfirmed)?;
    // Held until the retirement returns.
    let _guard = lock().map_err(|_| RetireError::Locked)?;
    retire(component).await
}

/// `retire_steps` with text errors, for the tests of that flow. A failed retirement that
/// gives no reason counts as unconfirmed.
#[cfg(test)]
async fn retire_authorized<G, Authorize, Retire>(
    id: &str,
    authorize: impl FnOnce() -> Authorize,
    lock: impl FnOnce() -> Result<G, String>,
    retire: impl FnOnce(Component) -> Retire,
) -> Result<(), String>
where
    Authorize: Future<Output = Result<(), String>>,
    Retire: Future<Output = Result<(), String>>,
{
    retire_steps(id, authorize, lock, |component| {
        let retirement = retire(component);
        async move { retirement.await.map_err(|_| RetireError::Unconfirmed) }
    })
    .await
    .map_err(String::from)
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/source.rs");
}

#[cfg(test)]
mod retirement_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/retirement.rs"
    );
}

#[cfg(test)]
mod peer_tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/peer.rs");
}

#[cfg(test)]
mod maintenance_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/maintenance.rs"
    );
}
