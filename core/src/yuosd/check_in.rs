//! Tells Yu OS that this computer is in use when a week or month starts, so the
//! project knows how many there are.
//!
//! The server adds one to the totals of that week, month and year. The computer
//! itself says which of them it was not counted in yet, so nothing that
//! identifies it is sent: the id is random, new for each check-in and only keeps
//! a retry from counting twice. `/etc/yuos/no-check-in` turns it off; Settings
//! creates and removes that file.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Datelike;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Only `yuosd.service` sets it, so a `yuosd` that a build or a test starts is
/// never counted.
const SERVER: &str = "YUOS_CHECK_IN_URL";

/// UTC, so a trip to another time zone changes nothing.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Periods {
    /// Weeks start on Monday, like the first day of the common era.
    week: i32,
    month: u32,
    year: i32,
}

impl Periods {
    fn now() -> Self {
        let today = chrono::Utc::now().date_naive();
        Self {
            week: (today.num_days_from_ce() - 1) / 7,
            month: today.month(),
            year: today.year(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// The week of the first check-in.
    first_week: Option<i32>,
    /// When the server last counted this computer.
    counted: Option<Periods>,
    /// The check-in it has not confirmed yet, with its id.
    pending: Option<(Periods, String)>,
}

pub fn spawn() {
    let Ok(server) = std::env::var(SERVER) else {
        return;
    };
    // The installation media is not an installed system.
    if Path::new("/run/live/medium").exists() {
        return;
    }
    tokio::spawn(async move {
        // The network needs a moment after startup.
        let mut wait = Duration::from_secs(60);
        loop {
            tokio::time::sleep(wait).await;
            wait = Duration::from_secs(10 * 60);
            if let Err(error) = check_in(&server).await {
                tracing::debug!(%error, "check-in failed");
            }
        }
    });
}

pub fn enabled() -> bool {
    !off_switch().exists()
}

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    if !enabled {
        return std::fs::write(off_switch(), "");
    }
    match std::fs::remove_file(off_switch()) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn off_switch() -> PathBuf {
    crate::paths::config_dir().join("no-check-in")
}

async fn check_in(server: &str) -> Result<(), String> {
    if !enabled() {
        return Ok(());
    }
    let path = crate::paths::data_dir().join("check-in.json");
    let mut state: State = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let now = Periods::now();
    if state.counted == Some(now) {
        return Ok(());
    }
    let id = match &state.pending {
        Some((periods, id)) if *periods == now => id.clone(),
        _ => {
            let id = uuid::Uuid::new_v4().simple().to_string();
            // Saved before it is sent, so a restart repeats the same id.
            state.pending = Some((now, id.clone()));
            save(&path, &state)?;
            id
        }
    };
    let new_year = state.counted.is_none_or(|last| last.year != now.year);
    let first_in: Vec<&str> = [
        ("week", state.counted.is_none_or(|last| last.week != now.week)),
        ("month", new_year || state.counted.is_none_or(|last| last.month != now.month)),
        ("year", new_year),
    ]
    .into_iter()
    .filter_map(|(period, first)| first.then_some(period))
    .collect();
    // 0 only for the very first check-in. Four weeks are enough to see how many
    // computers stay in use.
    let age = state.first_week.map_or(0, |first| (now.week - first).clamp(1, 5));
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?
        .post(server)
        .json(&json!({
            "id": id,
            "first_in": first_in,
            "age": age,
            "system": system(),
            "environment": environment().await?,
            "arch": std::env::consts::ARCH,
            "version": version(),
        }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    state.first_week.get_or_insert(now.week);
    state.counted = Some(now);
    state.pending = None;
    save(&path, &state)
}

fn save(path: &Path, state: &State) -> Result<(), String> {
    let bytes = serde_json::to_vec(state).map_err(|error| error.to_string())?;
    crate::agent::util::atomic_write_with_fsync(path, &bytes).map_err(|error| error.to_string())
}

pub(super) fn system() -> &'static str {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    match crate::sysinfo::parse_os_release(&release).get("ID").map(String::as_str) {
        Some("yuos") => "yuos",
        Some("ubuntu") => "ubuntu",
        Some("debian") => "debian",
        _ => "other",
    }
}

pub(super) async fn environment() -> Result<&'static str, String> {
    let container = detect_virt("--container").await?;
    Ok(match container.as_str() {
        "none" if detect_virt("--vm").await? == "none" => "physical",
        "none" => "vm",
        "wsl" => "wsl",
        _ => "container",
    })
}

async fn detect_virt(kind: &str) -> Result<String, String> {
    let output = tokio::process::Command::new("/usr/bin/systemd-detect-virt")
        .arg(kind)
        .output()
        .await
        .map_err(|error| format!("systemd-detect-virt: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `0.1.0+r20261227.01` for a release, `0.1.0` for a build from source.
pub(super) fn version() -> &'static str {
    match crate::BUILD_VERSION.split_once(':') {
        Some((_epoch, version)) if version.contains("+r") => version,
        _ => env!("CARGO_PKG_VERSION"),
    }
}
