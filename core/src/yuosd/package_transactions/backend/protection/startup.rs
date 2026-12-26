//! Brings the saved component expectations up to date once, when the system service starts.
//!
//! This only records what is installed. It does not decide what may be removed, and a
//! failure never stops the service. A save can fail after replacing the record, so the
//! next reader must check which record is visible.

use std::future::Future;
use std::path::Path;

use super::expectations::Profile;
use super::profile_store::Store;
use super::reconcile::Snapshot;
use super::source;
use crate::yuosd::app_mutation::hold_package_manager;
use crate::yuosd::app_store::{PUBLICATION, apt};

/// The socket in `yuosd.service`. A daemon on any other socket is not the system service.
const SOCKET: &str = "/run/yuos/yuosd.sock";

/// The caller must finish this before it serves requests or starts background work.
pub(in crate::yuosd) async fn check_components(socket: &Path) {
    if !enabled(unsafe { libc::geteuid() }, socket) {
        return;
    }
    let guard = || {
        // The order every package change uses. Nothing else runs yet, so do not wait.
        let publication = PUBLICATION.try_lock().map_err(|error| error.to_string())?;
        let transaction = apt::TRANSACTION
            .try_lock()
            .map_err(|error| error.to_string())?;
        let package_manager = hold_package_manager()?;
        // Dropped in this order: the locks taken last are released first.
        Ok((package_manager, transaction, publication))
    };
    let save = |profile: &Profile| Store::system().save(profile);
    if let Err(error) = refresh(guard, source::current, save).await {
        tracing::error!(%error, "System component startup check did not complete");
    }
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
mod tests {
    include!("../../../../../test/unit/yuosd/package_transactions/backend/protection/startup.rs");
}
