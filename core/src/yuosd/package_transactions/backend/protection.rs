//! Built-in packages that no package transaction may remove.

mod expectations;
mod installs;
mod inventory;
mod manifest;
mod plan;
mod profile;
mod profile_store;
mod reconcile;
mod rollback;
mod roots;
mod source;
mod startup;

use super::Action;
use profile_store::Store;
pub(super) use installs::{begin_components, finish_components};
pub(super) use plan::check_with;
pub(super) use reconcile::Snapshot;
pub(super) use source::current;
pub(in crate::yuosd) use roots::{Roots, built_in, removal_roots};
pub(in crate::yuosd) use source::retire_request;
pub(in crate::yuosd) use startup::check_components;

/// Every member of `CORE` in `yuos-sdk/rust/src/packages.rs`, then the desktop roots.
const BUILT_IN: &[&str] = &[
    "yuos-core", "yuos-app-activity-monitor", "yuos-app-browser", "yuos-app-capture",
    "yuos-app-settings", "yuos-app-files", "yuos-app-store", "yuos-app-launcher",
    "yuos-app-notifications", "yuos-apps-agent", "quickshell", "xwayland",
    "yuos-base", "yuos-desktop", "yuos-desktop-ubuntu",
];

fn name(package: &str) -> &str {
    package.split_once(':').map_or(package, |(name, _)| name)
}

/// Whether `actions` install, upgrade or reinstall a package `begin_components` records.
/// Decided from the saved plan alone, so it still holds after the archives are deleted.
pub(super) fn installs_components(actions: &[Action]) -> bool {
    actions
        .iter()
        .filter(|action| action.version.is_some() || action.architecture.is_some())
        .any(|action| expectations::component_of(name(&action.package)).is_ok())
}

/// Recovery's counterpart of `finish_components`: see `Store::finish_if_pending`.
pub(super) fn settle_components(id: &str, verified_unchanged: bool) -> Result<bool, String> {
    Store::system().finish_if_pending(id, verified_unchanged)
}

/// `targets` are the packages the operation itself asked to remove. They only choose
/// the reason: a built-in package stays whether it was named or would go with another.
pub(super) fn check_roots(actions: &[Action], targets: &[&str]) -> Result<(), String> {
    let removed = actions.iter().filter(|a| a.version.is_none()).map(|a| a.package.as_str());
    check_removed(removed, targets)
}

pub(super) fn check_removed<'a>(
    removed: impl Iterator<Item = &'a str>,
    targets: &[&str],
) -> Result<(), String> {
    let blocked = removed
        .map(name)
        .filter(|package| BUILT_IN.contains(package))
        .map(|package| (!targets.iter().any(|target| name(target) == package), package))
        // Named packages first, then by name, whatever order APT listed them in.
        .min();
    match blocked {
        None => Ok(()),
        Some((false, package)) => Err(format!(
            "PROTECTED_DIRECT: {package} is part of Yu OS and cannot be removed"
        )),
        Some((true, package)) => Err(format!(
            "PROTECTED_DEPENDENCY: this change would also remove {package}, which is part of Yu OS"
        )),
    }
}

#[cfg(test)]
mod tests {
    include!("../../../../test/unit/yuosd/package_transactions/backend/protection.rs");
}
