//! Installed-App removal through the OS-retained package intent.
//!
//! Root owns consent, impact review and execution; this only submits one
//! exact removal and waits for Root's terminal transaction state.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

const YU: &str = "/usr/local/bin/yu";
const RECEIPTS_DIR: &str = "/var/lib/yuos/app-store/installed";
const CORE: &[&str] = &[
    "yuos-core", "yuos-app-activity-monitor", "yuos-app-browser", "yuos-app-capture",
    "yuos-app-settings", "yuos-app-files", "yuos-app-store", "yuos-app-launcher",
    "yuos-app-notifications", "yuos-apps-agent", "quickshell", "xwayland",
];

fn snapshot_receipts() -> Vec<(String, String, Vec<PathBuf>)> {
    let Ok(entries) = std::fs::read_dir(RECEIPTS_DIR) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let bytes = std::fs::read(entry.path()).ok()?;
            let value: Value = serde_json::from_slice(&bytes).ok()?;
            let app_id = value["app_id"].as_str()?.to_string();
            let package = value["package"].as_str()?.to_string();
            let synced = value["synced_files"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(PathBuf::from))
                        .collect()
                })
                .unwrap_or_default();
            Some((app_id, package, synced))
        })
        .collect()
}

/// Package that installed each of `paths` (snapshot-installed Yu Apps or Debian packages).
pub fn owners(paths: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut map: HashMap<PathBuf, String> = Command::new("dpkg-query")
        .arg("-S")
        .args(paths)
        .output()
        .ok()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| {
                    let (packages, path) = line.split_once(": ")?;
                    let package = packages.split(", ").next()?.split(':').next()?.trim();
                    (!package.is_empty() && !packages.starts_with("diversion"))
                        .then(|| (PathBuf::from(path), package.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();

    if map.len() < paths.len() {
        let receipts = snapshot_receipts();
        for path in paths {
            if map.contains_key(path) {
                continue;
            }
            for (app_id, package, synced) in &receipts {
                let app_root = PathBuf::from("/usr/lib/yuos/apps").join(app_id);
                if path == &app_root || path.starts_with(&app_root) || synced.contains(path) {
                    map.insert(path.clone(), package.clone());
                    break;
                }
            }
        }
    }
    map
}

/// The subset of `packages` whose removal leaves the OS itself usable.
pub fn removable(packages: &[String]) -> HashSet<String> {
    let mut allowed: HashSet<String> = Command::new("dpkg-query")
        .args(["-W", "-f=${Package} ${Essential}\\n"])
        .args(packages)
        .output()
        .ok()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| {
                    let (package, essential) = line.split_once(' ')?;
                    (essential != "yes" && !CORE.contains(&package)).then(|| package.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    let snapshot_pkgs: HashSet<String> = snapshot_receipts()
        .into_iter()
        .map(|(_, package, _)| package)
        .collect();
    for package in packages {
        if snapshot_pkgs.contains(package) && !CORE.contains(&package.as_str()) {
            allowed.insert(package.clone());
        }
    }
    allowed
}

/// Remove `packages` and wait until Root reports the transaction finished.
pub fn remove(packages: &[String]) -> Result<(), String> {
    let mut packages = packages.to_vec();
    packages.sort();
    packages.dedup();
    if packages.is_empty() {
        return Err("Nothing to remove".into());
    }
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| error.to_string())?;
    let id: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let call = |mode: &str| -> Result<Value, String> {
        let mut args = vec![
            "__package_intent".to_string(), "--retained".into(), mode.into(), id.clone(), "remove".into(),
        ];
        args.extend(packages.iter().cloned());
        crate::yu_call_json_with_binary(YU, "package", "intent", args).map_err(|error| error.to_string())
    };

    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let mut mode = "submit";
    loop {
        let reply = call(mode)?;
        match reply["status"].as_str() {
            Some("permission_required" | "permission_ready") => {}
            Some("accepted") => mode = "status",
            Some("transaction") => {
                mode = "status";
                let record = &reply["transaction"];
                match record["phase"].as_str() {
                    Some("applied") if record["completion"]["status"] == "applied" => return Ok(()),
                    Some("not_applied" | "indeterminate") => {
                        return Err(record["error"].as_str().unwrap_or("The app was not removed").into());
                    }
                    _ => {}
                }
            }
            _ => return Err(reply["reason"].as_str().unwrap_or("The app was not removed").into()),
        }
        if Instant::now() >= deadline {
            return Err("Removal is still waiting for confirmation".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
