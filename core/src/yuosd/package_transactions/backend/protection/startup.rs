//! Brings the saved component expectations up to date when the system service starts, and
//! again whenever the dpkg database is seen to have changed while the service runs.
//!
//! This only records what is installed. It does not decide what may be removed, and a
//! failure never stops the service. A save can fail after replacing the record, so the
//! next reader must check which record is visible.
//!
//! The later checks belong to one background task that lives as long as the service. No
//! request starts one or can point it elsewhere, and none waits for one: a check runs only
//! while `app_store::try_component_check` admits it, which it does only while no package
//! request is admitted. A request that arrives during a check is refused at once as busy
//! instead of queueing on the package locks, and a check that finds requests admitted is
//! skipped until the next round. The check at startup and an administrator retiring a
//! component are not background checks and take the locks as before. Every 30 seconds the task
//! reads the file metadata of the fixed dpkg status file and of the entries in the dpkg
//! updates directory. That reading is only a reason to look again: components and
//! protection are always decided from the dpkg inventory, read under the package locks.
//!
//! A change that leaves the same metadata behind, or is undone between two readings, is
//! not seen. A change during a check is seen by the reading taken after it, and the state
//! is then checked again in the next round.

use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::future::Future;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use tokio::sync::MutexGuard;
use tokio::task::AbortHandle;

use super::expectations::Profile;
use super::profile_store::Store;
use super::reconcile::Snapshot;
use super::source;
use crate::yuosd::app_mutation::hold_package_manager;
use crate::yuosd::app_store::{PUBLICATION, apt, try_component_check};

/// The socket in `yuosd.service`. A daemon on any other socket is not the system service.
const SOCKET: &str = "/run/yuos/yuosd.sock";
/// Where dpkg keeps the state of every package.
const STATUS: &str = "/var/lib/dpkg/status";
/// Where dpkg journals the changes it has not yet merged into the status file.
const UPDATES: &str = "/var/lib/dpkg/updates";
/// The pause before every background check, the first one included.
const PAUSE: Duration = Duration::from_secs(30);

/// Stops the background check when dropped. The caller keeps this for as long as it
/// serves.
#[must_use]
pub(in crate::yuosd) struct Watch(Option<AbortHandle>);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

/// The caller must finish this before it serves requests or starts background work.
pub(in crate::yuosd) async fn check_components(socket: &Path) -> Watch {
    if !enabled(unsafe { libc::geteuid() }, socket) {
        return Watch(None);
    }
    let before = sample();
    // Nothing else runs yet, so the locks are free. A failed reading does not skip this.
    let save = |profile: &Profile| Store::system().save(profile);
    let refreshed = refresh(hold_locks, source::current, save).await;
    if let Err(error) = &refreshed {
        tracing::error!(%error, "System component startup check did not complete");
    }
    // Only a saved result between two equal readings lets the first background check rest.
    let seen = match (before, refreshed) {
        (Ok(before), Ok(())) => sample().ok().filter(|after| *after == before),
        _ => None,
    };
    Watch(Some(tokio::spawn(watch(seen)).abort_handle()))
}

/// The only background check. Each round ends before the next pause starts, so two never
/// overlap, and a failed round is tried again only after the pause.
async fn watch(mut seen: Option<Sample>) {
    // The last failure written to the log, so that a lasting failure is logged once.
    let mut reported = None;
    loop {
        tokio::time::sleep(PAUSE).await;
        let save = |profile: &Profile| Store::system().save(profile);
        let check = || async {
            // Held until the locks are released again, so no request ever waits for this.
            let _admission = try_component_check()?;
            refresh(hold_locks, source::current, save).await
        };
        let failure = observe_once(&mut seen, sample, check).await.err();
        if failure != reported {
            match &failure {
                Some(error) => {
                    tracing::error!(%error, "System component background check did not complete");
                }
                None => tracing::info!("System component background check completed again"),
            }
            reported = failure;
        }
    }
}

/// One background round. `seen` is the reading the saved record was last confirmed
/// against. An equal reading ends the round without locks, inventory or a save. Otherwise
/// `refresh` runs once, and `seen` is set only when it succeeds between two equal readings.
/// Every failure forgets `seen`, so the next round checks again whatever it reads.
async fn observe_once<T: Eq, F>(
    seen: &mut Option<T>,
    mut sample: impl FnMut() -> Result<T, String>,
    refresh: impl FnOnce() -> F,
) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    // The errors can quote paths or package data, so each is replaced by a fixed message.
    const UNREAD: &str = "The dpkg state could not be observed";
    let Ok(before) = sample() else {
        *seen = None;
        return Err(UNREAD.into());
    };
    if seen.as_ref() == Some(&before) {
        return Ok(());
    }
    // A refresh that fails may still have replaced the record.
    *seen = None;
    refresh()
        .await
        .map_err(|_| "The system components could not be checked after a dpkg change")?;
    let after = sample().map_err(|_| UNREAD)?;
    if after != before {
        return Err("The dpkg state changed during the check".into());
    }
    *seen = Some(before);
    Ok(())
}

/// What `lstat` reports for one file. Equal values do not prove equal contents.
#[derive(PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    mode: u32,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            mode: metadata.mode(),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

/// One reading of the dpkg database. It is compared with other readings and nothing else.
#[derive(PartialEq, Eq)]
struct Sample {
    status: Stamp,
    updates: Stamp,
    entries: Vec<(OsString, Stamp)>,
}

/// Reads metadata only and follows no symbolic link. The status file must be a regular
/// file and the updates directory a directory; anything else is an error, not a reading.
fn sample() -> Result<Sample, String> {
    let read = |path: &Path| fs::symlink_metadata(path).map_err(|error| error.to_string());
    let status = read(Path::new(STATUS))?;
    if !status.file_type().is_file() {
        return Err("the dpkg status file is not a regular file".into());
    }
    let updates = read(Path::new(UPDATES))?;
    if !updates.file_type().is_dir() {
        return Err("the dpkg updates directory is not a directory".into());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(UPDATES).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        entries.push((entry.file_name(), Stamp::of(&read(&entry.path())?)));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(Sample {
        status: Stamp::of(&status),
        updates: Stamp::of(&updates),
        entries,
    })
}

/// Every lock a package change takes, held until this is dropped.
pub(super) struct Locks {
    // Dropped in this order: the locks taken last are released first.
    _package_manager: [File; 2],
    _transaction: MutexGuard<'static, ()>,
    _publication: MutexGuard<'static, ()>,
}

/// Takes the locks in the order every package change uses and never waits: a lock that
/// is busy or missing is an error, and the locks already taken are released again.
pub(super) fn hold_locks() -> Result<Locks, String> {
    let publication = PUBLICATION.try_lock().map_err(|error| error.to_string())?;
    let transaction = apt::TRANSACTION
        .try_lock()
        .map_err(|error| error.to_string())?;
    // The dpkg frontend lock, then the dpkg database lock.
    let package_manager = hold_package_manager()?;
    Ok(Locks {
        _package_manager: package_manager,
        _transaction: transaction,
        _publication: publication,
    })
}

fn enabled(uid: u32, socket: &Path) -> bool {
    uid == 0 && socket == Path::new(SOCKET)
}

/// Holds the guard until the result is saved. The errors of the three steps can quote
/// paths or package data, so each is replaced by a fixed message.
async fn refresh<G, Read>(
    guard: impl FnOnce() -> Result<G, String>,
    read: impl FnOnce() -> Read,
    save: impl FnOnce(&Profile) -> Result<(), String>,
) -> Result<(), String>
where
    Read: Future<Output = Result<Snapshot, String>>,
{
    let _guard = guard().map_err(|_| "The package locks could not be held; nothing was saved")?;
    let snapshot = read()
        .await
        .map_err(|_| "The system components could not be read; nothing was saved")?;
    save(&snapshot.profile)
        .map_err(|_| "The system component record could not be saved completely")?;
    Ok(())
}

#[cfg(test)]
mod admission_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/observation_admission.rs"
    );
}

#[cfg(test)]
mod observation_tests {
    include!(
        "../../../../../test/unit/yuosd/package_transactions/backend/protection/observation.rs"
    );
}

#[cfg(test)]
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/startup.rs");
}
