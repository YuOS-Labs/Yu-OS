//! Records, before dispatch, the component packages one final APT plan installs.
//!
//! Internal step only: it installs nothing, grants nothing and takes no lock. The caller
//! already holds `PUBLICATION` and `apt::TRANSACTION`, and neither may be taken again here.

use std::path::Path;

use super::super::{Action, Plan, cache};
use super::inventory::candidate_dependencies;
use super::profile_store::Store;
use super::{name, source};
use crate::apps::debian;
use crate::yuosd::app_store::apt;

/// Must match packaging/deb/stage-component.sh.
const PROVIDERS: [&str; 4] = [
    "yuos-core",
    "yuos-base",
    "yuos-desktop",
    "yuos-desktop-ubuntu",
];
/// The eight columns `package_transactions/impact.rs` requests from an archive.
const FORMAT: &str = "--showformat=${Package}\\t${Version}\\t${Architecture}\\tinstalled\\t${Depends}\\t${Pre-Depends}\\t${Provides}\\t${Multi-Arch}\\n";

/// Returns `false`, without reading or writing anything, if `plan` installs no component
/// package. Otherwise checks every component archive first, then saves the current
/// expectations and records the whole batch once, and returns `true`.
///
/// The caller also holds the `DeliveryLock` and has already called `check_prepared`. It
/// keeps the package locks until `finish_components` returns.
///
/// Any error means the plan must not be dispatched. The errors are fixed text. After a
/// failed save the new record may already be visible, so the caller reads it again before
/// deciding what to do next. Nothing here retries.
pub(in super::super) async fn begin_components(id: &str, plan: &Plan) -> Result<bool, String> {
    let archives = match_archives(&plan.actions, &plan.delivery.packages)?;
    if archives.is_empty() {
        return Ok(false);
    }
    if unsafe { libc::geteuid() } != 0 {
        return Err("Component installations can only be recorded by Root".into());
    }
    check_id(id)?;
    let directory = cache(id).map_err(|_| "Invalid package transaction identity")?;

    let mut batch = Vec::new();
    for archive in archives {
        let dependencies = read_dependencies(&directory, archive).await?;
        batch.push((archive.identity.package.as_str(), dependencies));
    }
    let batch: Vec<(&str, Vec<&str>)> = batch
        .iter()
        .map(|(package, names)| (*package, names.iter().map(String::as_str).collect()))
        .collect();
    let providers: Vec<(&str, &[&str])> = batch
        .iter()
        .map(|(package, names)| (*package, names.as_slice()))
        .collect();

    let snapshot = source::current()
        .await
        .map_err(|_| "The system components could not be read before installation")?;
    let store = Store::system();
    store
        .save(&snapshot.profile)
        .map_err(|_| "Cannot save the component expectations; read them again before continuing")?;
    store.begin_install(id, &providers)?;
    Ok(true)
}

/// Ends the batch `begin_components` recorded, under the same package locks. Only the
/// controller calls this, and only after it has verified the outcome.
///
/// The components always stay protected: nothing here infers that the plan changed
/// nothing. After an error the caller reads the record again before deciding what to do.
pub(in super::super) fn finish_components(id: &str) -> Result<(), String> {
    check_id(id)?;
    Store::system().finish_install(id, false)
}

/// Accepts only the form the record does, which is stricter than `cache`. Checked before
/// anything on disk is touched, because the store reads the record first.
fn check_id(id: &str) -> Result<(), String> {
    let valid = id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid {
        return Err("Invalid package transaction identity".into());
    }
    Ok(())
}

/// Pairs every component package the plan installs, upgrades or reinstalls with its one
/// archive, in the order of `actions`. Empty if the plan installs none. Any archive of a
/// component that no such action names is an error, and so is an ambiguous file.
fn match_archives<'a>(
    actions: &[Action],
    archives: &'a [apt::Package],
) -> Result<Vec<&'a apt::Package>, String> {
    let fail = || String::from("The component archives do not match the package plan exactly");
    // Without the architecture suffix, so that a suffixed name is refused, not overlooked.
    let is_component = |package: &str| PROVIDERS.contains(&name(package));
    let installs: Vec<&Action> = actions
        .iter()
        .filter(|action| action.version.is_some() || action.architecture.is_some())
        .filter(|action| is_component(&action.package))
        .collect();
    let candidates: Vec<&apt::Package> = archives
        .iter()
        .filter(|archive| is_component(&archive.identity.package))
        .collect();
    if installs.len() != candidates.len() {
        return Err(fail());
    }
    if installs.is_empty() {
        return Ok(Vec::new());
    }
    // Every name, because an unusual spelling could hide that two archives share a file.
    if !archives.iter().all(|archive| is_file_name(&archive.file)) {
        return Err(fail());
    }

    let mut matched: Vec<&apt::Package> = Vec::new();
    for action in installs {
        let (Some(version), Some(architecture)) = (&action.version, &action.architecture) else {
            return Err(fail());
        };
        let mut found = candidates.iter().copied().filter(|archive| {
            PROVIDERS.contains(&action.package.as_str())
                && archive.identity.package == action.package
                && archive.identity.version == *version
                && archive.identity.architecture == *architecture
        });
        let (Some(archive), None) = (found.next(), found.next()) else {
            return Err(fail());
        };
        let repeated = matched
            .iter()
            .any(|other| other.identity.package == archive.identity.package);
        let users = archives
            .iter()
            .filter(|other| other.file == archive.file)
            .count();
        if repeated || users != 1 {
            return Err(fail());
        }
        matched.push(archive);
    }
    Ok(matched)
}

/// Whether `file` is one plain name, which cannot lead out of the archive directory.
fn is_file_name(file: &str) -> bool {
    !file.contains(|c: char| c == '\\' || c.is_control())
        && Path::new(file).file_name().is_some_and(|name| name == file)
}

/// The direct dependencies the planned archive declares. The bytes are compared with the
/// plan before and after they are read.
async fn read_dependencies(
    directory: &Path,
    archive: &apt::Package,
) -> Result<Vec<String>, String> {
    let path = directory.join(&archive.file);
    let check = || -> Result<(), String> {
        let unchanged = path.canonicalize().is_ok_and(|actual| actual == path)
            && debian::file_binding(&path)
                .is_ok_and(|(size, sha256)| size == archive.size && sha256 == archive.sha256);
        if !unchanged {
            return Err("A component archive differs from the package plan".into());
        }
        Ok(())
    };
    let text = path.to_str().ok_or("Invalid component archive path")?;

    check()?;
    let args = vec!["--show".into(), FORMAT.into(), text.into()];
    let output = apt::run("/usr/bin/dpkg-deb", args, None, None)
        .await
        .map_err(|_| "A component archive could not be read")?;
    check()?;

    let identity = &archive.identity;
    candidate_dependencies(
        &identity.package,
        &identity.version,
        &identity.architecture,
        &output.stdout,
    )
    .map_err(|_| "The metadata of a component archive is not valid")?
    .ok_or_else(|| "A component archive does not provide a component".into())
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/installs.rs");
}
