//! Whether a complete simulated plan may remove what it removes.
//!
//! `check_plan` joins the three existing rules over one batch: an unknown component pauses
//! every removal, a built-in package stays, and a missing or damaged component keeps its
//! known direct dependencies. See "Component expectations"
//! in `package_transactions/MODULE.md`.
//!
//! It is a pure function of its arguments. It reads, saves and solves nothing, and an `Ok`
//! replaces neither the authorization of the request nor any later check. `check_with` makes
//! the one observation a plan with removals needs and saves nothing either.

use std::future::Future;

use super::manifest::Component;
use super::profile::Health;
use super::reconcile::Snapshot;
use super::{Action, check_roots, name};

/// The text `Snapshot::check_removals` uses, so that a failed observation and an unknown
/// component read the same.
const UNKNOWN: &str = "PROTECTION_UNKNOWN: the state of a Yu OS system component is not known, so nothing can be removed";

/// `actions` is the complete plan `simulation` returned, and `targets` are the packages the
/// operation itself asked to remove. `snapshot` is the observation made for this same check,
/// or `None` if it failed. The actions of the APT hook do not carry the purge intent or the
/// queried name, so they never qualify for the exception below.
///
/// A plan that removes nothing passes, whatever is known, so a repair is never blocked here.
/// Otherwise an unknown state is reported first, then the built-in packages with the reason
/// and order of `check_roots`, then the known dependencies.
///
/// The only exception to the built-in packages is a purge of the configuration that a
/// retired component left behind: see `purges_residual`. It covers that one action, and the
/// dependency check still sees it.
pub(in super::super) fn check_plan(
    snapshot: Option<&Snapshot>,
    actions: &[Action],
    targets: &[&str],
) -> Result<(), String> {
    let removed: Vec<&str> = actions
        .iter()
        .filter(|action| action.version.is_none())
        .map(|action| action.package.as_str())
        .collect();
    if removed.is_empty() {
        return Ok(());
    }
    // Before the built-in packages, because their exception relies on the observation.
    let snapshot = snapshot
        .filter(|snapshot| {
            [Component::Core, Component::Base, Component::Desktop]
                .iter()
                .all(|component| snapshot.health(*component) != Health::Unknown)
        })
        .ok_or(UNKNOWN)?;
    let judged: Vec<Action> = actions
        .iter()
        .filter(|action| !purges_residual(snapshot, action, actions, targets))
        .cloned()
        .collect();
    check_roots(&judged, targets)?;
    snapshot.check_removals(&removed)
}

/// `check_plan` over the state `read` observes now, for the complete plan of one simulation.
///
/// A plan that removes nothing passes without a read. Otherwise `read` runs exactly once,
/// and a failed read is the unknown state: its error can quote what it read, so it is
/// dropped. Nothing is saved and no lock is taken.
pub(in super::super) async fn check_with<Read>(
    actions: &[Action],
    targets: &[&str],
    read: impl FnOnce() -> Read,
) -> Result<(), String>
where
    Read: Future<Output = Result<Snapshot, String>>,
{
    if actions.iter().all(|action| action.version.is_some()) {
        return Ok(());
    }
    let snapshot = read().await.ok();
    check_plan(snapshot.as_ref(), actions, targets)
}

/// Whether `action` only purges the configuration left by a retired component, and nothing
/// in the plan or the request says otherwise.
///
/// Every architecture named by the query, the action or a target must be the observed one.
/// Without any, the observed one is meant, because the inventory lists a provider only once.
fn purges_residual(
    snapshot: &Snapshot,
    action: &Action,
    actions: &[Action],
    targets: &[&str],
) -> bool {
    let package = action.package.as_str();
    // An old version would mean that the package is still installed.
    if !action.purge
        || action.old_version.is_some()
        || action.version.is_some()
        || action.architecture.is_some()
        || name(&action.query) != package
    {
        return false;
    }
    // A second action about the same package leaves it unclear what would happen to it.
    let mentions = actions
        .iter()
        .filter(|other| name(&other.package) == package || name(&other.query) == package)
        .count();
    if mentions != 1 {
        return false;
    }
    let named = targets
        .iter()
        .copied()
        .filter(|target| name(target) == package)
        .chain([action.query.as_str()])
        .filter_map(|query| query.split_once(':'))
        .map(|(_, architecture)| architecture);
    snapshot.retired_residual(package, None)
        && action
            .old_architecture
            .as_deref()
            .into_iter()
            .chain(named)
            .all(|architecture| snapshot.retired_residual(package, Some(architecture)))
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/plan.rs");
}
