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

/// The package in the list `dpkg-query -S` prints before a path, without its architecture.
/// A path that several packages own has no single one to manage.
fn sole_owner(packages: &str) -> Option<&str> {
    let mut names = packages
        .split(", ")
        .map(|package| package.split(':').next().unwrap_or_default().trim());
    let first = names.next().filter(|name| !name.is_empty())?;
    names.all(|name| name == first).then_some(first)
}

/// Package that installed each of `paths` (snapshot-installed Yu Apps or Debian packages).
/// A path without an entry has no known owner, or more than one.
pub fn owners(paths: &[PathBuf]) -> HashMap<PathBuf, String> {
    let listing = Command::new("dpkg-query")
        .arg("-S")
        .args(paths)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    resolve_owners(paths, &listing, snapshot_receipts)
}

/// Snapshot receipts only answer for paths that dpkg does not list at all.
fn resolve_owners(
    paths: &[PathBuf],
    listing: &str,
    receipts: impl FnOnce() -> Vec<(String, String, Vec<PathBuf>)>,
) -> HashMap<PathBuf, String> {
    let mut found: HashMap<PathBuf, Option<String>> = listing
        .lines()
        .filter(|line| !line.starts_with("diversion"))
        .filter_map(|line| {
            let (packages, path) = line.split_once(": ")?;
            Some((
                PathBuf::from(path),
                sole_owner(packages).map(str::to_string),
            ))
        })
        .collect();

    if paths.iter().any(|path| !found.contains_key(path)) {
        let receipts = receipts();
        for path in paths {
            if found.contains_key(path) {
                continue;
            }
            for (app_id, package, synced) in &receipts {
                let app_root = PathBuf::from("/usr/lib/yuos/apps").join(app_id);
                if path.starts_with(&app_root) || synced.contains(path) {
                    found.insert(path.clone(), Some(package.clone()));
                    break;
                }
            }
        }
    }
    found
        .into_iter()
        .filter_map(|(path, owner)| Some((path, owner?)))
        .collect()
}

/// Why a package cannot be removed; this answer is only for display and the
/// backend decides again when a removal is submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Component,
    Required,
    Essential,
    Unknown,
    Absent,
}

/// Whether a package can be removed; this answer is only for display and the
/// backend decides again when a removal is submitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removable {
    Yes,
    No {
        reason: Reason,
        required_by: Vec<String>,
    },
}

/// The most package names sent in one backend query.
const QUERY_BATCH: usize = 512;

/// Asks the backend which of `packages` can be removed; this answer is only for
/// display and the backend decides again when a removal is submitted.
pub fn removable(packages: &[String]) -> HashMap<String, Removable> {
    removable_in_batches(packages, |batch| {
        let mut args = vec!["__package_query".to_string(), "removable".to_string()];
        args.extend(batch.iter().cloned());
        crate::yu_call_json_with_binary(YU, "package", "query", args)
            .map_err(|error| error.to_string())
    })
}

/// Queries `packages` through `call` in batches of at most `QUERY_BATCH`, returning one
/// answer per distinct requested name. A batch whose call or reply is wrong is entirely
/// unknown; other batches are unaffected.
fn removable_in_batches(
    packages: &[String],
    mut call: impl FnMut(&[String]) -> Result<Value, String>,
) -> HashMap<String, Removable> {
    let mut unique: Vec<String> = Vec::with_capacity(packages.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(packages.len());
    for package in packages {
        if seen.insert(package.as_str()) {
            unique.push(package.clone());
        }
    }
    let mut answers = HashMap::with_capacity(unique.len());
    for batch in unique.chunks(QUERY_BATCH) {
        let parsed = match call(batch) {
            Ok(reply) => parse_removable(batch, &reply),
            Err(_) => None,
        };
        for (index, package) in batch.iter().enumerate() {
            let answer = parsed
                .as_ref()
                .and_then(|answers| answers.get(index))
                .cloned()
                .unwrap_or(Removable::No {
                    reason: Reason::Unknown,
                    required_by: Vec::new(),
                });
            answers.insert(package.clone(), answer);
        }
    }
    answers
}

/// Reads one reply for `request`, in request order. Returns `None` when any part of the
/// reply does not match the frozen answer shape.
fn parse_removable(request: &[String], reply: &Value) -> Option<Vec<Removable>> {
    let listed = reply.get("packages")?.as_array()?;
    if listed.len() != request.len() {
        return None;
    }
    let mut parsed = Vec::with_capacity(listed.len());
    for (package, entry) in request.iter().zip(listed) {
        let entry = entry.as_object()?;
        if entry.get("package")?.as_str()? != package.as_str() {
            return None;
        }
        let removable = entry.get("removable")?.as_bool()?;
        let reason = entry.get("reason")?.as_str()?;
        let required_by = entry
            .get("required_by")?
            .as_array()?
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>()?;
        if removable {
            if !reason.is_empty() || !required_by.is_empty() {
                return None;
            }
            parsed.push(Removable::Yes);
        } else {
            let reason = match reason {
                "component" => Reason::Component,
                "required" => Reason::Required,
                "essential" => Reason::Essential,
                "unknown" => Reason::Unknown,
                "absent" => Reason::Absent,
                _ => return None,
            };
            parsed.push(Removable::No { reason, required_by });
        }
    }
    Some(parsed)
}

/// Remove `packages` and wait for the outcome.
///
/// Returns `Ok(())` only when Root confirmed the removal. There are two kinds of error:
///
/// - Root refused or ended the request, and nothing was removed. The error is Root's reason,
///   or "The app was not removed".
/// - The outcome is unknown. The error begins with "The removal could not be confirmed", or
///   is the error of the request itself: Root may have received it even though no reply came.
///
/// The text does not always tell the two apart. After any error, refresh the installed list
/// before saying that the app is still installed.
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
    wait_for_removal(call, || {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_secs(1)));
        Instant::now() < deadline
    })
}

/// The result cannot be told apart from a removal that happened. Root's own explanation
/// follows it after a colon and a space, if there is one.
const UNKNOWN: &str =
    "The removal could not be confirmed. Refresh the list to see whether the app is still installed";
const NOT_REMOVED: &str = "The app was not removed";
const NOT_ACCEPTED: &str = "Removal is still waiting for confirmation";
/// This many failed queries in a row end the wait.
const MAX_FAILED_QUERIES: u32 = 5;

/// Waits for the terminal state of one removal. `call` sends the request in the given mode,
/// always for the same invocation. `pause` waits before the next request and returns false
/// once the time is up.
fn wait_for_removal(
    mut call: impl FnMut(&str) -> Result<Value, String>,
    mut pause: impl FnMut() -> bool,
) -> Result<(), String> {
    let unknown = |note: &str| {
        if note.is_empty() {
            UNKNOWN.to_owned()
        } else {
            format!("{UNKNOWN}: {note}")
        }
    };
    let mut accepted = false;
    let mut failed_queries = 0;
    loop {
        let failure = match call(if accepted { "status" } else { "submit" }) {
            Err(error) if !accepted => return Err(error),
            Err(error) => Some(error),
            Ok(reply) => match reply["status"].as_str() {
                Some(status @ ("accepted" | "transaction")) => {
                    accepted = true;
                    failed_queries = 0;
                    if status == "transaction" {
                        let record = &reply["transaction"];
                        let error = record["error"].as_str().filter(|text| !text.is_empty());
                        match record["phase"].as_str() {
                            Some("applied") if record["completion"]["status"] == "applied" => {
                                return Ok(());
                            }
                            Some("not_applied") => return Err(error.unwrap_or(NOT_REMOVED).into()),
                            Some("indeterminate") => return Err(unknown(error.unwrap_or_default())),
                            _ => {}
                        }
                    }
                    None
                }
                Some("permission_required" | "permission_ready") if !accepted => None,
                _ => {
                    let reason = reply["reason"].as_str().filter(|text| !text.is_empty());
                    if !accepted {
                        return Err(reason.unwrap_or(NOT_REMOVED).into());
                    }
                    Some(reason.unwrap_or_default().into())
                }
            },
        };
        if let Some(note) = failure {
            failed_queries += 1;
            if failed_queries == MAX_FAILED_QUERIES {
                return Err(unknown(&note));
            }
        }
        if !pause() {
            return Err(if accepted { UNKNOWN } else { NOT_ACCEPTED }.into());
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/packages.rs"));
}
