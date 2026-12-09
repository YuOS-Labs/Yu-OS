//! Installed-App removal through the OS-retained package intent.
//!
//! Root owns consent, impact review and execution; this only submits one
//! exact removal and waits for Root's terminal transaction state.

use std::io::Read;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

const YU: &str = "/usr/local/bin/yu";
const CORE: &[&str] = &[
    "yuos-core", "yuos-app-settings", "yuos-app-files", "yuos-app-store",
    "yuos-app-launcher", "quickshell", "xwayland",
];

/// Debian package that installed `path`.
pub fn owner(path: &std::path::Path) -> Option<String> {
    let output = Command::new("dpkg-query").arg("-S").arg(path).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let line = text.lines().next()?;
    let (packages, _) = line.split_once(": ")?;
    let package = packages.split(", ").next()?.split(':').next()?.trim();
    (!package.is_empty()).then(|| package.to_string())
}

/// Whether removing `package` leaves the OS itself usable.
pub fn removable(package: &str) -> bool {
    if CORE.contains(&package) {
        return false;
    }
    Command::new("dpkg-query")
        .args(["-W", "-f=${Essential}", package])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout != b"yes")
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
