//! Periodic maintenance of settled package requests.

use std::collections::HashSet;
use std::path::Path;
use std::sync::TryLockError;
use std::time::Duration;

use super::{HISTORY, Phase, Record, active, app_store, path, reached_components, read, records};

fn settled(record: &Record) -> bool {
    matches!(record.phase, Phase::Applied | Phase::NotApplied)
        && record.cleanup_inflight.is_none()
        && !reached_components(record)
}

fn expired(records: &[Record], running: &HashSet<String>) -> Vec<String> {
    let mut candidates: Vec<_> = records
        .iter()
        .filter(|record| !running.contains(&record.request_id) && settled(record))
        .map(|record| (&record.accepted_at, &record.request_id))
        .collect();
    candidates.sort_unstable();
    candidates.truncate(candidates.len().saturating_sub(HISTORY));
    candidates.into_iter().map(|(_, id)| id.clone()).collect()
}

fn sweep(
    list: impl FnOnce() -> Result<Vec<Record>, String>,
    running: impl FnOnce() -> Result<HashSet<String>, String>,
    read: impl Fn(&str) -> Result<Record, String>,
    remove: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    let records = list()?;
    let running = running()?;
    let mut result = Ok(());
    for id in expired(&records, &running) {
        // A controller may have saved its final outcome and left the registry
        // between the directory scan and the registry snapshot.
        let attempt = read(&id).and_then(|record| {
            if settled(&record) {
                remove(&id)
            } else {
                Ok(())
            }
        });
        if attempt.is_err() {
            result = attempt;
        }
    }
    result
}

/// Leave acceptance free so a rollback can reach the typed busy refusal.
fn exclusively<T>(work: impl FnOnce() -> T) -> Option<T> {
    let _check = app_store::try_component_check().ok()?;
    Some(work())
}

/// Flatpak controllers can run without package admission. Skip the round
/// if their registry is busy rather than waiting for its lock.
fn round() -> Option<Result<(), String>> {
    let mut busy = false;
    let running = || {
        active().try_lock().map(|ids| ids.clone()).map_err(|error| {
            busy = matches!(error, TryLockError::WouldBlock);
            "Root package controller registry is unavailable".to_string()
        })
    };
    let result = sweep(records, running, read, |id| {
        std::fs::remove_file(path(id)?).map_err(|error| error.to_string())
    });
    (!busy).then_some(result)
}

#[must_use]
pub(in crate::yuosd) struct Maintenance(Option<tokio::task::JoinHandle<()>>);

impl Drop for Maintenance {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

pub(in crate::yuosd) fn maintain_history(socket: &Path) -> Maintenance {
    if unsafe { libc::geteuid() } != 0 || socket != Path::new("/run/yuos/yuosd.sock") {
        return Maintenance(None);
    }
    Maintenance(Some(tokio::spawn(async {
        let mut reported = false;
        loop {
            tokio::time::sleep(Duration::from_secs(600)).await;
            let Some(result) = exclusively(round).flatten() else {
                continue;
            };
            if result.is_err() && !reported {
                tracing::error!("Package history maintenance did not complete");
            }
            reported = result.is_err();
        }
    })))
}

#[cfg(test)]
mod tests {
    include!("../../../test/unit/yuosd/package_transactions/retention.rs");
}
