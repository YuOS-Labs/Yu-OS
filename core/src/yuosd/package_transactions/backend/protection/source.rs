//! Collects the current state of the protected components from this machine.
//!
//! Read-only: nothing here saves the result or decides what may be removed. The caller
//! holds the lock around the whole read-change-save cycle. Any source that cannot be read
//! is an error, never an empty observation.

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
use crate::yuosd::app_store::apt;
use crate::yuosd::packages::query_package_owners;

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

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/source.rs");
}
