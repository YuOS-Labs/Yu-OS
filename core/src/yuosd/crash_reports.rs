//! Tells the project where a Yu OS program crashed, if the owner agreed to it.
//!
//! The project publishes what it gets as a GitHub issue. A report therefore has the
//! program, the functions it was in and the kind of computer, and nothing from its
//! memory, messages, arguments or files. Only a program that is exactly as Yu OS
//! released it counts, because nobody can look up a crash in somebody's own build.
//! `/etc/yuos/crash-reports` turns this on; setup and Settings create that file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Only `yuosd.service` sets it, as for `check_in`.
const SERVER: &str = "YUOS_CRASH_REPORT_URL";
const APPS: &str = "/usr/lib/yuos/apps";
const SYSTEM: [&str; 3] = ["yuos-core", "yuos-base", "yuos-desktop"];
/// The message ID of systemd-coredump.
const COREDUMP: &str = "fc2e22bc6ee647b6b90729ab34a250b1";
/// A program that fails in another place each time must not send a report for each.
const PROBLEMS_A_DAY: usize = 20;

#[derive(Default, Serialize, Deserialize)]
struct State {
    /// Where to go on in the journal.
    cursor: Option<String>,
    /// When the newest kernel crash that was read was saved.
    kernel: i64,
    known: BTreeMap<String, Known>,
}

/// A problem this computer has had, in one version of the program.
#[derive(Serialize, Deserialize)]
struct Known {
    problem: Problem,
    /// How often it happened since the last report.
    times: u32,
    /// The day of the last report.
    sent: Option<NaiveDate>,
    /// Of the report that is on its way, so the server can tell a retry.
    id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Problem {
    kind: String,
    repository: String,
    program: String,
    version: String,
    root: bool,
    signal: String,
    /// `src/main.rs:12` of a panic. Its message can quote the owner's data and stays here.
    location: String,
    frames: Vec<Frame>,
    /// The versions of the system libraries in `frames`.
    libraries: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Frame {
    function: Option<String>,
    module: String,
    offset: String,
}

/// A program as Yu OS released it.
#[derive(Clone)]
struct Program {
    repository: &'static str,
    name: String,
    version: String,
    /// Its Debian package. Empty for an App, which only uses Debian's libraries.
    package: String,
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
            if let Err(error) = report(&server).await {
                tracing::debug!(%error, "crash report failed");
            }
        }
    });
}

pub fn enabled() -> bool {
    turned_on().is_some()
}

pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    if enabled {
        return std::fs::write(switch(), "");
    }
    for path in [switch(), state_path()] {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

fn switch() -> PathBuf {
    crate::paths::config_dir().join("crash-reports")
}

fn state_path() -> PathBuf {
    crate::paths::data_dir().join("crash-reports.json")
}

/// When the owner agreed. Earlier crashes are not sent.
fn turned_on() -> Option<i64> {
    std::fs::metadata(switch()).ok().map(|file| file.mtime())
}

async fn report(server: &str) -> Result<(), String> {
    let path = state_path();
    let Some(since) = turned_on() else {
        let _ = std::fs::remove_file(path);
        return Ok(());
    };
    let mut state: State = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut state = tokio::task::spawn_blocking(move || {
        read_journal(&mut state, since)?;
        read_kernel_crashes(&mut state, since);
        Ok::<_, String>(state)
    })
    .await
    .map_err(|error| error.to_string())??;
    let today = chrono::Utc::now().date_naive();
    state
        .known
        .retain(|_, known| known.times > 0 || known.sent.is_some_and(|day| (today - day).num_days() < 90));
    save(&path, &state)?;
    send(server, &mut state, &path, today).await
}

fn save(path: &Path, state: &State) -> Result<(), String> {
    let bytes = serde_json::to_vec(state).map_err(|error| error.to_string())?;
    crate::agent::util::atomic_write_with_fsync(path, &bytes).map_err(|error| error.to_string())
}

/// One report a day for each problem.
async fn send(server: &str, state: &mut State, path: &Path, today: NaiveDate) -> Result<(), String> {
    let waiting: Vec<String> = state
        .known
        .iter()
        .filter(|(_, known)| known.times > 0 && known.sent != Some(today))
        .map(|(key, _)| key.clone())
        .collect();
    if waiting.is_empty() {
        return Ok(());
    }
    let computer = computer().await?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?;
    for key in waiting {
        if !enabled() {
            return Ok(());
        }
        let Some(known) = state.known.get_mut(&key) else {
            continue;
        };
        let id = known.id.get_or_insert_with(|| uuid::Uuid::new_v4().simple().to_string());
        let report = json!({
            "id": id,
            "times": known.times,
            "first": known.sent.is_none(),
            "problem": known.problem,
            "computer": computer,
        });
        // Saved before it is sent, so a restart repeats the same id.
        save(path, state)?;
        let status = client
            .post(server)
            .json(&report)
            .send()
            .await
            .map_err(|error| error.to_string())?
            .status();
        if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(status.to_string());
        }
        // Counted, or refused because it does not show where the mistake is.
        if let Some(known) = state.known.get_mut(&key) {
            known.sent = Some(today);
            known.times = 0;
            known.id = None;
        }
        save(path, state)?;
    }
    Ok(())
}

impl State {
    fn count(&mut self, mut problem: Problem, package: &str) {
        let Problem { kind, program, version, location, frames, .. } = &problem;
        let functions = frames.iter().filter_map(|frame| frame.function.as_deref());
        let place: Vec<&str> =
            if location.is_empty() { functions.take(5).collect() } else { vec![location] };
        // Without names or a line, nobody could find the mistake.
        if location.is_empty() && place.len() < 3 {
            return;
        }
        let key = json!([kind, program, version, place]).to_string();
        if let Some(known) = self.known.get_mut(&key) {
            if location.is_empty() || frames.is_empty() {
                known.times = known.times.saturating_add(1).min(100_000);
            } else {
                // The program aborted after a panic, which is counted already.
                problem.libraries = libraries(frames, package);
                known.problem = problem;
            }
            return;
        }
        let today = chrono::Utc::now().date_naive();
        let busy = |known: &&Known| known.times > 0 || known.sent == Some(today);
        if self.known.values().filter(busy).count() < PROBLEMS_A_DAY {
            problem.libraries = libraries(&problem.frames, package);
            self.known.insert(key, Known { problem, times: 1, sent: None, id: None });
        }
    }
}

/// Crashes from systemd-coredump, and what Rust programs print when they panic.
fn read_journal(state: &mut State, since: i64) -> Result<(), String> {
    let position = match &state.cursor {
        Some(cursor) => format!("--after-cursor={cursor}"),
        None => format!("--since=@{since}"),
    };
    let mut journal = Command::new("/usr/bin/journalctl")
        .args([
            "--quiet",
            "--no-pager",
            "--output=json",
            // Without it, long stacks are left out.
            "--all",
            "--show-cursor",
            "--grep=^Process .* dumped core|^thread .* panicked at ",
            "--output-fields=MESSAGE,MESSAGE_ID,SYSLOG_IDENTIFIER,_EXE,_PID,_UID,\
             COREDUMP_EXE,COREDUMP_PID,COREDUMP_UID,COREDUMP_SIGNAL_NAME",
        ])
        .arg(position)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("journalctl: {error}"))?;
    let mut programs: HashMap<PathBuf, Option<Program>> = HashMap::new();
    let mut panics: HashMap<String, String> = HashMap::new();
    for line in journal.stdout.take().map(BufReader::new).into_iter().flat_map(BufRead::lines) {
        let line = line.map_err(|error| error.to_string())?;
        if let Some(cursor) = line.strip_prefix("-- cursor: ") {
            state.cursor = Some(cursor.to_owned());
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let text = |field: &str| text(&entry[field]);
        let crashed = text("MESSAGE_ID") == COREDUMP;
        let message = text("MESSAGE");
        let (exe, pid, uid) = if crashed {
            (text("COREDUMP_EXE"), text("COREDUMP_PID"), text("COREDUMP_UID"))
        } else {
            (text("_EXE"), text("_PID"), text("_UID"))
        };
        let signal = text("COREDUMP_SIGNAL_NAME");
        // Rust prints the panic, then may abort: one problem.
        let panicked = if signal == "SIGABRT" { panics.remove(&pid) } else { None };
        let location = if crashed { panicked } else { panic_location(&message) };
        if !crashed && location.is_none() {
            continue;
        }
        let path = if exe.is_empty() || exe == "/usr/bin/systemd-cat" {
            // The journal looks for the program a moment after it wrote: it can be gone
            // by then, or still be the command that `yuos-app-launch` starts it with.
            let name = text("SYSLOG_IDENTIFIER");
            let app = Path::new(APPS).join(&name).join("app.json");
            if app.exists() { app } else { Path::new("/usr/local/bin").join(name) }
        } else {
            PathBuf::from(exe)
        };
        let at = text("__REALTIME_TIMESTAMP").parse::<i64>().unwrap_or_default() / 1_000_000;
        // Replaced since, so its version is not the one that crashed.
        if message.contains(" (deleted) + 0x")
            || !std::fs::metadata(&path).is_ok_and(|file| file.ctime() <= at)
        {
            continue;
        }
        let program = programs.entry(path).or_insert_with_key(|path| released(path)).clone();
        let Some(Program { repository, name, version, package }) = program else {
            continue;
        };
        if let (false, Some(location)) = (crashed, &location) {
            panics.insert(pid, location.clone());
        }
        let kind = match (&location, signal.as_str()) {
            (Some(_), _) => "panic",
            // `yuos-anr-dialog` ends an App that stopped responding with it.
            (None, "SIGXCPU") => "hang",
            _ => "crash",
        };
        let problem = Problem {
            kind: kind.into(),
            repository: repository.into(),
            program: name,
            version,
            root: uid == "0",
            signal,
            location: location.unwrap_or_default(),
            frames: if crashed { frames(&message) } else { Vec::new() },
            libraries: BTreeMap::new(),
        };
        state.count(problem, &package);
    }
    let _ = journal.wait();
    Ok(())
}

/// `journalctl` gives a field that is not plain text as its bytes.
fn text(field: &Value) -> String {
    match field {
        Value::String(text) => text.clone(),
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes.iter().filter_map(|byte| byte.as_u64()?.try_into().ok()).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => String::new(),
    }
}

/// The thread that crashed, which systemd-coredump puts first.
fn frames(message: &str) -> Vec<Frame> {
    static FRAME: OnceLock<Regex> = OnceLock::new();
    let frame = FRAME.get_or_init(|| {
        Regex::new(r"#\d+\s+0x[0-9a-f]+ (\S+) \((\S+) \+ (0x[0-9a-f]+)\)").unwrap()
    });
    let thread = message.split("Stack trace of thread ").nth(1).unwrap_or_default();
    frame
        .captures_iter(thread)
        .take(30)
        .map(|part| Frame {
            function: Some(&part[1]).filter(|name| *name != "n/a" && name.len() <= 1000).map(String::from),
            module: part[2].rsplit('/').next().unwrap_or_default().to_owned(),
            offset: part[3].to_owned(),
        })
        .collect()
}

/// `src/main.rs:12` from `thread 'main' (4321) panicked at src/main.rs:12:5:`
fn panic_location(message: &str) -> Option<String> {
    static PANIC: OnceLock<Regex> = OnceLock::new();
    PANIC
        .get_or_init(|| Regex::new(r"^thread .* panicked at ([^\s'\x22]+\.rs:\d+):\d+:?(?:\n|$)").unwrap())
        .captures(message)
        .map(|part| source(&part[1]))
}

/// Leaves out the folders of the computer that built it:
/// `/home/runner/.cargo/registry/src/index.crates.io-1949/winit-0.30.5/src/window.rs:9`
fn source(location: &str) -> String {
    static BUILD: OnceLock<[Regex; 2]> = OnceLock::new();
    let [folders, checkout] = BUILD.get_or_init(|| {
        [
            r"^.*/(?:registry/src/[^/]+|git/checkouts|rustc/[0-9a-f]+|yuos-app|Yu-OS)/",
            // `libcosmic-41009aea1d72760b/3f1c2d4/src/lib.rs`
            r"^([^/]+)-[0-9a-f]{16}/[0-9a-f]+/",
        ]
        .map(|pattern| Regex::new(pattern).unwrap())
    });
    let path = folders.replace(location, "");
    let path = checkout.replace(&path, "$1/");
    if path.starts_with('/') {
        return path.rsplit('/').next().unwrap_or_default().to_owned();
    }
    path.into_owned()
}

fn read_kernel_crashes(state: &mut State, since: i64) {
    let Ok(release) = std::fs::read_to_string("/proc/sys/kernel/osrelease") else {
        return;
    };
    let after = state.kernel.max(since);
    // systemd-pstore puts them here at the next start, some backends one folder deeper.
    let mut folders = vec![PathBuf::from("/var/lib/systemd/pstore")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(file) = entry.metadata() else { continue };
            if file.is_dir() {
                folders.push(entry.path());
            } else if entry.file_name() == "dmesg.txt" && file.mtime() > after {
                state.kernel = state.kernel.max(file.mtime());
                let log = std::fs::read(entry.path()).unwrap_or_default();
                let log = String::from_utf8_lossy(&log);
                // After an update, the kernel that crashed is not the one that runs now.
                if log.contains(release.trim()) {
                    let problem = Problem {
                        kind: "kernel".into(),
                        repository: "Yu-OS".into(),
                        program: "kernel".into(),
                        version: release.trim().into(),
                        root: false,
                        signal: String::new(),
                        location: String::new(),
                        frames: kernel_frames(&log),
                        libraries: BTreeMap::new(),
                    };
                    state.count(problem, "");
                }
            }
        }
    }
}

/// The function that failed and the calls to it.
fn kernel_frames(log: &str) -> Vec<Frame> {
    static CALL: OnceLock<Regex> = OnceLock::new();
    let call = CALL.get_or_init(|| {
        Regex::new(r"([A-Za-z_][\w.]*)\+(0x[0-9a-f]+)/0x[0-9a-f]+(?: \[(\w+)\])?").unwrap()
    });
    let begins = ["BUG: ", "Oops: ", "Kernel panic - ", "general protection fault", "kernel BUG at "];
    log.lines()
        .skip_while(|line| !begins.iter().any(|begin| line.contains(begin)))
        // The kernel is not sure about these.
        .filter(|line| !line.contains(" ? "))
        .filter_map(|line| call.captures(line))
        .take(30)
        .map(|part| Frame {
            function: Some(part[1].to_owned()),
            module: part.get(3).map_or("kernel", |module| module.as_str()).to_owned(),
            offset: part[2].to_owned(),
        })
        .collect()
}

/// The program behind a file, if Yu OS ships it and nobody changed it.
fn released(path: &Path) -> Option<Program> {
    if let Ok(path) = path.strip_prefix(APPS) {
        return released_app(path.components().next()?.as_os_str().to_str()?);
    }
    let package = owner(path)?;
    let package = package.split(':').next()?;
    let system = SYSTEM.contains(&package);
    if !system && !package.starts_with("yuos-") {
        let depends = output("dpkg-query", &[&["-W", "-f=${Depends}, "][..], &SYSTEM].concat());
        let mut depends = depends.split([',', '|']).filter_map(|name| name.split_whitespace().next());
        if !depends.any(|name| name == package) {
            return None;
        }
    }
    // `??5??????   /usr/bin/x`; a `c` before the path marks a configuration file.
    let changed = output("dpkg", &["--verify", package])
        .lines()
        .any(|line| line.starts_with("??5") && line.split_whitespace().nth(1) != Some("c"));
    let version = installed_version(package)?;
    if changed || (system && !version.contains("+r")) {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_owned();
    Some(Program { repository: "Yu-OS", name, version, package: package.to_owned() })
}

/// Apps with the signature of the project. Other publishers fix their own.
fn released_app(id: &str) -> Option<Program> {
    use crate::provenance::{verify::verify_package, PackageKind, VerifyOptions};

    let folder = Path::new(APPS).join(id);
    let trust = crate::provenance::trust_store();
    let options = VerifyOptions::new(PackageKind::App).expect_id(id);
    let package = verify_package(&folder, &options, &trust).ok()?;
    super::app_sessions::verify_vendor_app(&package, &trust).ok()?;
    let version = super::app_store::snapshot::installed_receipts()
        .remove(id)
        .filter(|receipt| receipt.content_digest == package.content_digest())
        .map(|receipt| receipt.release_version)
        .or_else(|| installed_version(&owner(&folder.join("app.json"))?))?;
    Some(Program { repository: "yuos-app", name: id.to_owned(), version, package: String::new() })
}

fn output(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).output();
    output.map_or_else(|_| String::new(), |output| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `libc6:amd64` for `/usr/lib/x86_64-linux-gnu/libc.so.6`
fn owner(path: &Path) -> Option<String> {
    let found = output("dpkg-query", &["-S", path.to_str()?]);
    Some(found.lines().next()?.rsplit_once(": ")?.0.to_owned())
}

fn installed_version(package: &str) -> Option<String> {
    let version = output("dpkg-query", &["-W", "-f=${Version}", package]);
    // Without the epoch, as in the name of a release.
    let version = version.split_once(':').map_or(version.as_str(), |(_, version)| version);
    (!version.is_empty()).then(|| version.to_owned())
}

/// The versions of Debian's libraries in the stack of a program from `package`.
fn libraries(frames: &[Frame], package: &str) -> BTreeMap<String, String> {
    let names: BTreeSet<String> = frames
        .iter()
        .filter(|frame| frame.module.contains(".so"))
        .map(|frame| format!("*/{}", frame.module))
        .collect();
    if names.is_empty() {
        return BTreeMap::new();
    }
    let args: Vec<&str> = std::iter::once("-S").chain(names.iter().map(String::as_str)).collect();
    let found = output("dpkg-query", &args);
    let found: Vec<(&str, &str)> = found.lines().filter_map(|line| line.rsplit_once(": ")).collect();
    let folder = format!("/usr/lib/{}-linux-gnu/", std::env::consts::ARCH);
    found
        .iter()
        .filter_map(|(owner, path)| Some((owner, path.strip_prefix(&folder)?)))
        // The desktop has its own copy of some, and uses that.
        .filter(|(_, name)| {
            !found.iter().any(|(owner, path)| *owner == package && path.ends_with(&format!("/{name}")))
        })
        .filter_map(|(owner, name)| Some((name.to_owned(), installed_version(owner)?)))
        .collect()
}

async fn computer() -> Result<Value, String> {
    let read = |path: &str| {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        text.chars().filter(|letter| (' '..='~').contains(letter) && *letter != '`').collect::<String>()
    };
    let model = [read("/sys/class/dmi/id/sys_vendor"), read("/sys/class/dmi/id/product_name")].join(" ");
    let graphics: BTreeSet<String> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        // `card1`, not its outputs such as `card1-eDP-1`.
        .filter(|card| card.file_name().to_string_lossy().trim_start_matches("card").parse::<u32>().is_ok())
        .map(|card| {
            let device = card.path().join("device");
            let id = |name: &str| read(&device.join(name).to_string_lossy()).replace("0x", "");
            let driver = std::fs::read_link(device.join("driver")).unwrap_or_default();
            let driver = driver.file_name().unwrap_or_default().to_string_lossy().into_owned();
            format!("{}:{} {driver}", id("vendor"), id("device"))
        })
        .collect();
    Ok(json!({
        // Computers without DMI, such as Macs with Apple chips.
        "model": if model.trim().is_empty() { read("/proc/device-tree/model") } else { model },
        "graphics": graphics.into_iter().collect::<Vec<_>>().join(", "),
        "arch": std::env::consts::ARCH,
        "environment": super::check_in::environment().await?,
        "kernel": read("/proc/sys/kernel/osrelease"),
        "system": super::check_in::system(),
        "release": super::check_in::version(),
    }))
}
