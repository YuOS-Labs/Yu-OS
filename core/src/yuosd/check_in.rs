//! Tells Yu OS once a week that this computer is in use, so the project knows
//! how many there are.
//!
//! The server adds one to a weekly total. Nothing that identifies the computer
//! is sent: the id is random, changes every week and only keeps a retry from
//! counting twice. `/etc/yuos/no-check-in` turns it off; Settings creates and
//! removes that file.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;

/// Only `yuosd.service` sets it, so a `yuosd` that a build or a test starts is
/// never counted.
const SERVER: &str = "YUOS_CHECK_IN_URL";

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// The week in which this computer was first counted.
    first_week: Option<u64>,
    /// The latest week, its id and whether the server has counted it.
    week: u64,
    id: String,
    counted: bool,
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
                tracing::debug!(%error, "weekly check-in failed");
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
    let week = this_week();
    if state.week == week && state.counted {
        return Ok(());
    }
    if state.week != week {
        state.week = week;
        state.id = uuid::Uuid::new_v4().simple().to_string();
        state.counted = false;
        // Saved before it is sent, so a restart repeats the same id.
        save(&path, &state)?;
    }
    let first_week = *state.first_week.get_or_insert(week);
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?
        .post(server)
        .json(&json!({
            "id": state.id,
            // Four weeks are enough to see how many computers stay in use.
            "age": week.saturating_sub(first_week).min(5),
            "system": system(),
            "environment": environment().await?,
            "arch": std::env::consts::ARCH,
            "version": version(),
        }))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    state.counted = true;
    save(&path, &state)
}

fn save(path: &Path, state: &State) -> Result<(), String> {
    let bytes = serde_json::to_vec(state).map_err(|error| error.to_string())?;
    crate::agent::util::atomic_write_with_fsync(path, &bytes).map_err(|error| error.to_string())
}

/// Weeks start on Monday, UTC. 1970-01-01 was a Thursday.
fn this_week() -> u64 {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / (24 * 60 * 60);
    (days + 3) / 7
}

fn system() -> &'static str {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    match crate::sysinfo::parse_os_release(&release).get("ID").map(String::as_str) {
        Some("yuos") => "yuos",
        Some("ubuntu") => "ubuntu",
        Some("debian") => "debian",
        _ => "other",
    }
}

async fn environment() -> Result<&'static str, String> {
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
fn version() -> &'static str {
    match crate::BUILD_VERSION.split_once(':') {
        Some((_epoch, version)) if version.contains("+r") => version,
        _ => env!("CARGO_PKG_VERSION"),
    }
}
