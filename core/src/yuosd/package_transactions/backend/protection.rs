//! Built-in packages that no package transaction may remove.

mod expectations;
mod inventory;
mod manifest;
mod profile;
mod profile_store;
mod reconcile;
mod rollback;
mod source;
mod startup;

use super::Action;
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

/// `targets` are the packages the operation itself asked to remove. They only choose
/// the reason: a built-in package stays whether it was named or would go with another.
pub(super) fn check_roots(actions: &[Action], targets: &[&str]) -> Result<(), String> {
    let blocked = actions
        .iter()
        .filter(|action| action.version.is_none())
        .map(|action| name(&action.package))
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
