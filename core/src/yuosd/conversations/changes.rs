//! @agent-file
//! Responsibility: answer when the owner's chat or Workspace list may read differently than before.
//! Key dependencies: saves made by this process, the task store's directories, and owner memory files.
//! Constraints: reports only that something changed; callers read the lists through their own routes.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::time::Instant;

use super::dto::ChangesRequest;
use super::{owner_uid, ClientIdentity};
use crate::paths;

/// Below the 30 second read timeout of `yuosd-client`.
const WAIT: Duration = Duration::from_secs(25);
const ACTIVE_JOBS: [&str; 3] = ["pending", "running", "waiting"];

static SAVES: LazyLock<watch::Sender<i64>> =
    LazyLock::new(|| watch::Sender::new(chrono::Utc::now().timestamp_millis()));

/// Only `yuosd` saves chat details and Workspaces, so it says so itself.
pub(in crate::yuosd) fn saved() {
    SAVES.send_modify(|count| *count += 1);
}

pub(in crate::yuosd) async fn wait(
    params: Value,
    client: &ClientIdentity,
) -> Result<Value, String> {
    let request: ChangesRequest = serde_json::from_value(params)
        .map_err(|err| format!("invalid conversation changes: {err}"))?;
    let owner = owner_uid(client)?;
    let files = Files::watch(owner)?;
    let mut saves = SAVES.subscribe();
    let until = Instant::now() + WAIT;
    loop {
        let cursor = cursor(owner);
        if request.seen.as_deref() != Some(cursor.as_str()) || Instant::now() >= until {
            return Ok(json!({ "cursor": cursor }));
        }
        tokio::select! {
            _ = saves.changed() => {}
            result = files.changed() => result?,
            _ = tokio::time::sleep_until(until) => {}
        }
    }
}

/// Task workers run outside `yuosd`, so which chats are busy and what they
/// have stored comes from the files.
fn cursor(owner: u32) -> String {
    let mut state = DefaultHasher::new();
    SAVES.borrow().hash(&mut state);
    for active in ACTIVE_JOBS {
        let mut jobs: Vec<_> = std::fs::read_dir(paths::agent_jobs_dir().join(active))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().ends_with(".json"))
            .collect();
        jobs.sort();
        jobs.hash(&mut state);
    }
    for name in ["memory.db", "memory.db-wal"] {
        std::fs::metadata(paths::yuosd_user_agent_state_dir(owner).join(name))
            .ok()
            // A reader creates and removes an empty WAL.
            .filter(|file| file.len() > 0)
            .map(|file| (file.mtime(), file.mtime_nsec(), file.len()))
            .hash(&mut state);
    }
    format!("{:016x}", state.finish())
}

#[cfg(target_os = "linux")]
struct Files(crate::watch::inotify_impl::InotifyFd);

#[cfg(target_os = "linux")]
impl Files {
    fn watch(owner: u32) -> Result<Self, String> {
        let watch = crate::watch::inotify_impl::InotifyFd::new()?;
        crate::agent::service::Store::open_default().map_err(|err| err.to_string())?;
        for active in ACTIVE_JOBS {
            watch.add_watch(
                &paths::agent_jobs_dir().join(active).to_string_lossy(),
                libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE,
            )?;
        }
        let memory = paths::yuosd_user_agent_state_dir(owner);
        if memory.is_dir() {
            watch.add_watch(
                &memory.to_string_lossy(),
                libc::IN_MODIFY | libc::IN_CREATE | libc::IN_DELETE,
            )?;
        }
        Ok(Self(watch))
    }

    async fn changed(&self) -> Result<(), String> {
        let fd = tokio::io::unix::AsyncFd::with_interest(
            self.0.as_raw_fd(),
            tokio::io::Interest::READABLE,
        )
        .map_err(|err| err.to_string())?;
        fd.readable()
            .await
            .map_err(|err| err.to_string())?
            .retain_ready();
        crate::watch::inotify_impl::read_events(self.0.as_raw_fd(), 0);
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
struct Files;

#[cfg(not(target_os = "linux"))]
impl Files {
    fn watch(_owner: u32) -> Result<Self, String> {
        Ok(Self)
    }

    async fn changed(&self) -> Result<(), String> {
        tokio::time::sleep(Duration::from_secs(1)).await;
        Ok(())
    }
}
