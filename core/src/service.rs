/// Generic service manager — a simplified systemd for agents.
///
/// Replaces hardcoded service management (e.g. browser.rs) with a
/// generic system that discovers service definitions from JSON files,
/// manages lifecycle (start/stop/restart), tracks health, and streams logs.
///
/// Service definitions live in `YUOS_SERVICES_DIR` (default `/usr/lib/yuos/services/`).
/// Each service is a subdirectory containing a `service.json`.
/// Runtime state (PID files, logs) lives in `YUOS_DATA_DIR/services/<name>/`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::caps::{require_or_json, Scope, Verb};

const MAX_LOG_BYTES: usize = 200_000;
const DEFAULT_LOG_TAIL: usize = 20;

// ---------------------------------------------------------------------------
// Service definition types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HealthConfig {
    #[serde(default)]
    url: Option<String>,
    #[serde(default = "default_interval")]
    interval_secs: u64,
    #[serde(default = "default_timeout")]
    timeout_secs: u64,
    #[serde(default = "default_grace")]
    start_grace_secs: u64,
}

fn default_interval() -> u64 {
    10
}
fn default_timeout() -> u64 {
    5
}
fn default_grace() -> u64 {
    15
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ServiceDef {
    name: String,
    #[serde(default)]
    description: String,
    command: String,
    #[serde(default)]
    workdir: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    health: Option<HealthConfig>,
    #[serde(default = "default_restart")]
    restart: String,
    #[serde(default)]
    depends_on: Vec<String>,
    /// Credential names to inject as environment variables on start.
    /// Values are loaded from `yu credential` store at start time.
    #[serde(default)]
    credentials: Vec<String>,
    #[serde(default)]
    lifecycle: Option<LifecycleHooks>,
}

fn default_restart() -> String {
    "on-failure".into()
}

// ---------------------------------------------------------------------------
// Lifecycle hooks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LifecycleHooks {
    /// Command to run before the service starts (e.g., DB migration)
    #[serde(default)]
    pre_start: Option<String>,
    /// Command to run after the service starts and is healthy
    #[serde(default)]
    post_start: Option<String>,
    /// Command to run before sending SIGTERM (e.g., drain connections, flush state)
    #[serde(default)]
    pre_stop: Option<String>,
    /// Command to run after the service has fully stopped (e.g., cleanup temp files)
    #[serde(default)]
    post_stop: Option<String>,
    /// Seconds to wait after pre_stop before sending SIGTERM (drain period)
    #[serde(default = "default_drain_timeout")]
    drain_timeout_secs: u64,
    /// Seconds to wait after SIGTERM before sending SIGKILL
    #[serde(default = "default_stop_timeout")]
    stop_timeout_secs: u64,
    /// Command to run to export state before shutdown (checkpoint)
    #[serde(default)]
    checkpoint_cmd: Option<String>,
}

fn default_drain_timeout() -> u64 {
    5
}

fn default_stop_timeout() -> u64 {
    10
}

// ---------------------------------------------------------------------------
// Directory helpers
// ---------------------------------------------------------------------------

fn services_dir() -> PathBuf {
    PathBuf::from(
        std::env::var("YUOS_SERVICES_DIR").unwrap_or_else(|_| "/usr/lib/yuos/services".into()),
    )
}

fn runtime_dir() -> PathBuf {
    crate::paths::data_dir().join("services")
}

fn service_runtime_dir(name: &str) -> PathBuf {
    runtime_dir().join(name)
}

fn pid_path(name: &str) -> PathBuf {
    service_runtime_dir(name).join("service.pid")
}

fn log_path(name: &str) -> PathBuf {
    service_runtime_dir(name).join("service.log")
}

fn lifecycle_lock_path(name: &str) -> PathBuf {
    service_runtime_dir(name).join("lifecycle.lock")
}

struct ServiceLifecycleLock {
    file: fs::File,
}

impl ServiceLifecycleLock {
    fn acquire(name: &str) -> Result<Self, String> {
        let dir = service_runtime_dir(name);
        fs::create_dir_all(&dir)
            .map_err(|error| format!("create service runtime directory: {error}"))?;
        let path = lifecycle_lock_path(name);
        let mut options = fs::OpenOptions::new();
        options.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
            #[cfg(target_os = "linux")]
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(&path)
            .map_err(|error| format!("open service lifecycle lock {}: {error}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
                return Err(format!(
                    "lock service lifecycle {}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(Self { file })
    }
}

impl Drop for ServiceLifecycleLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

// ---------------------------------------------------------------------------
// PID helpers
// ---------------------------------------------------------------------------

/// Read the PID file written by [`write_pid`].
///
/// Backward-compatible format: the file is either
/// ```text
/// 12345          # legacy (yu < this commit)
/// 12345:6789012  # pid plus /proc/<pid>/stat starttime ticks
/// ```
/// On legacy files the second tuple element is `None` — the caller
/// will then fall through to the basic `kill(pid, 0)` aliveness
/// check, which preserves the prior behaviour.
fn read_pid(name: &str) -> Option<(u32, Option<u64>)> {
    let raw = fs::read_to_string(pid_path(name)).ok()?;
    parse_pid_file_contents(&raw)
}

/// Parse a pid-file body into `(pid, optional starttime)`. Split out
/// of [`read_pid`] so it is unit-testable without poking the
/// filesystem (and without depending on the `YUOS_DATA_DIR` env var,
/// which is mutated by other tests in this crate).
fn parse_pid_file_contents(raw: &str) -> Option<(u32, Option<u64>)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((pid_s, st_s)) = s.split_once(':') {
        let pid: u32 = pid_s.parse().ok()?;
        let st: Option<u64> = st_s.parse().ok();
        Some((pid, st))
    } else {
        Some((s.parse().ok()?, None))
    }
}

/// Persist the running service's identity. We embed the kernel's
/// `starttime` (clock ticks since boot, field 22 of
/// `/proc/<pid>/stat`) alongside the pid so a later `yu service
/// stop` can detect pid-recycling: if the file says
/// `12345:6789012` but the pid currently has a different starttime,
/// some unrelated process now owns 12345 and we must NOT signal it.
///
/// On non-Linux the starttime probe returns `None` and we fall back
/// to writing just the pid — same as the legacy format.
fn write_pid(name: &str, pid: u32) {
    let path = pid_path(name);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let body = match crate::proc::read_start_time_ticks_pub(pid) {
        Some(st) => format!("{pid}:{st}"),
        None => pid.to_string(),
    };
    let _ = fs::write(&path, body);
}

fn clear_pid(name: &str) {
    let _ = fs::remove_file(pid_path(name));
}

fn is_alive(pid: u32) -> bool {
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, 0) == 0
    }
    #[cfg(not(unix))]
    {
        Command::new("cmd")
            .args(["/c", &format!("tasklist /FI \"PID eq {pid}\" /NH")])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Command line parsing
// ---------------------------------------------------------------------------

/// Parse a service definition's `command` field into argv.
///
/// Supports a POSIX-ish subset that covers the realistic ServiceDef
/// authoring surface without pulling in a full shell:
///
///   * whitespace separates tokens
///   * `'…'` single quotes: literal text, NO escape processing
///   * `"…"` double quotes: literal text, with `\"`, `\\`, `\$` and
///     `\\n`-style escapes — anything else after `\` inside `"…"` is
///     left as-is to match POSIX (backslash is only special before
///     `"`, `\`, `$`, `` ` `` and newline)
///   * `\<char>` outside quotes: literal `<char>` (e.g. `\ ` → space)
///   * unmatched quotes / a trailing backslash are reported as Err
///
/// Variable expansion, command substitution and globbing are NOT
/// performed — the kernel intentionally does not run service
/// commands through a shell, and a service author who needs those
/// should write a wrapper script.
fn parse_command(input: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if in_token {
                    out.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            '\'' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => cur.push(ch),
                        None => return Err("unterminated single quote".to_string()),
                    }
                }
            }
            '"' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(esc @ ('"' | '\\' | '$' | '`')) => cur.push(esc),
                            Some('\n') => {
                                // line continuation: drop both chars
                            }
                            Some(ch) => {
                                // POSIX: backslash is literal inside
                                // dquotes when it precedes anything
                                // other than the set above.
                                cur.push('\\');
                                cur.push(ch);
                            }
                            None => return Err("trailing backslash inside double quotes".to_string()),
                        },
                        Some(ch) => cur.push(ch),
                        None => return Err("unterminated double quote".to_string()),
                    }
                }
            }
            '\\' => {
                match chars.next() {
                    Some('\n') => {
                        // line continuation: drop both chars, no
                        // token break.
                    }
                    Some(ch) => {
                        in_token = true;
                        cur.push(ch);
                    }
                    None => return Err("trailing backslash".to_string()),
                }
            }
            _ => {
                in_token = true;
                cur.push(c);
            }
        }
    }

    if in_token {
        out.push(cur);
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// Health check
// ---------------------------------------------------------------------------

/// Longest accepted health-check or hook time limit. Keeps deadline
/// arithmetic finite for any configured value.
const MAX_WAIT_SECS: u64 = 86_400;
/// Extra time the parent allows on top of the health check's own limit
/// before it stops waiting for the checker process.
const HEALTH_PROBE_MARGIN: Duration = Duration::from_secs(2);

/// Outcome of one health check, kept apart so "nothing to check" and "could
/// not check" are never reported as an unhealthy service.
#[derive(Debug, Clone, PartialEq)]
enum HealthProbe {
    /// The service definition has no health URL.
    NotConfigured,
    Healthy,
    /// The check ran and the service did not answer successfully in time.
    Unhealthy,
    /// The check could not be run on this machine.
    Unavailable(String),
}

/// Run one health check against `url`. `timeout` bounds connecting and the
/// whole response; zero is treated as one second so it cannot mean "wait
/// forever". The parent enforces the same limit on the checker process.
fn probe_health_url(url: &str, timeout: u64) -> HealthProbe {
    let limit = timeout.clamp(1, MAX_WAIT_SECS);
    let limit_arg = limit.to_string();
    let mut child = match Command::new("curl")
        .args([
            "-s",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--connect-timeout",
            &limit_arg,
            "--max-time",
            &limit_arg,
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return HealthProbe::Unavailable(format!("cannot run curl: {e}")),
    };

    let deadline = Instant::now() + Duration::from_secs(limit) + HEALTH_PROBE_MARGIN;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    // curl enforces the limit itself and reports it as a
                    // failed check. Having to stop it here means the
                    // checker misbehaved, which says nothing about the
                    // service.
                    let _ = child.kill();
                    let _ = child.wait();
                    return HealthProbe::Unavailable(
                        "curl did not finish within its time limit".to_string(),
                    );
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return HealthProbe::Unavailable(format!("cannot wait for curl: {e}"));
            }
        }
    };

    match status.code() {
        Some(0) => {
            use std::io::Read;
            // curl has exited, so its short status line is already complete.
            let mut code = String::new();
            let read = match child.stdout.take() {
                Some(stdout) => stdout.take(64).read_to_string(&mut code).map(|_| ()),
                None => Err(std::io::Error::other("no output pipe")),
            };
            if let Err(e) = read {
                return HealthProbe::Unavailable(format!("cannot read curl result: {e}"));
            }
            let code = code.trim();
            let is_http_status = code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit());
            match code.as_bytes().first().copied() {
                Some(b'2' | b'3') if is_http_status => HealthProbe::Healthy,
                Some(b'1' | b'4' | b'5') if is_http_status => HealthProbe::Unhealthy,
                // No HTTP answer was reported (for example a non-HTTP URL).
                _ => HealthProbe::Unavailable("curl reported no HTTP status".to_string()),
            }
        }
        // Only exits that mean "the service was contacted, or should have
        // been reachable, and did not answer properly" count as a failed
        // check: connection refused (7), malformed reply (8), HTTP/2 or
        // HTTP/3 errors (16, 92, 95, 96), short transfer (18), timed out
        // (28), TLS handshake failed (35), empty reply (52), send or
        // receive failure (55, 56).
        Some(7 | 8 | 16 | 18 | 28 | 35 | 52 | 55 | 56 | 92 | 95 | 96) => HealthProbe::Unhealthy,
        // Everything else is curl being unable to carry out the check on
        // this machine: bad URL or options, missing features, name lookup,
        // proxy, local files such as the CA bundle, memory, and so on.
        Some(code) => {
            HealthProbe::Unavailable(format!("curl could not run the check (exit {code})"))
        }
        None => HealthProbe::Unavailable("curl was terminated by a signal".to_string()),
    }
}

/// The URL and time limit of the service's health check, or `None` when it
/// has no usable one. A blank URL is the same as no URL.
fn health_check_target(def: &ServiceDef) -> Option<(&str, u64)> {
    let health = def.health.as_ref()?;
    let url = health.url.as_deref()?.trim();
    if url.is_empty() {
        return None;
    }
    Some((url, health.timeout_secs))
}

fn probe_service_health(def: &ServiceDef) -> HealthProbe {
    match health_check_target(def) {
        Some((url, timeout)) => probe_health_url(url, timeout),
        None => HealthProbe::NotConfigured,
    }
}

/// How a probe is shown in command results: the `healthy` value (null when
/// there is no check or it could not be run) and, only when the check could
/// not be run, the reason to report as `health_error`.
fn health_report(probe: HealthProbe) -> (Option<bool>, Option<String>) {
    match probe {
        HealthProbe::NotConfigured => (None, None),
        HealthProbe::Healthy => (Some(true), None),
        HealthProbe::Unhealthy => (Some(false), None),
        HealthProbe::Unavailable(reason) => (None, Some(reason)),
    }
}

// ---------------------------------------------------------------------------
// Service discovery
// ---------------------------------------------------------------------------

fn discover_services() -> BTreeMap<String, ServiceDef> {
    let dir = services_dir();
    let mut services = BTreeMap::new();

    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return services,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest_path = path.join("service.json");
        if !manifest_path.is_file() {
            continue;
        }
        let data = match fs::read_to_string(&manifest_path) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let def: ServiceDef = match serde_json::from_str(&data) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let name = def.name.clone();
        services.insert(name, def);
    }

    services
}

fn find_service(name: &str) -> Result<ServiceDef, String> {
    let services = discover_services();
    services.get(name).cloned().ok_or_else(|| {
        let available: Vec<&String> = services.keys().collect();
        format!("service not found: {name}. available: {available:?}")
    })
}

// ---------------------------------------------------------------------------
// Log helpers
// ---------------------------------------------------------------------------

fn read_log_tail(name: &str, n: usize) -> String {
    let path = log_path(name);
    let (bytes, truncated) = match crate::proc::read_tail_bytes(&path, MAX_LOG_BYTES) {
        Ok(read) => read,
        Err(_) => return String::new(),
    };
    let text = String::from_utf8_lossy(&bytes);

    let content = if truncated {
        format!(
            "[truncated, showing last {}KB]\n{text}",
            MAX_LOG_BYTES / 1024
        )
    } else {
        text.into_owned()
    };

    let lines: Vec<&str> = content.lines().collect();
    if lines.len() > n {
        lines[lines.len() - n..].join("\n")
    } else {
        lines.join("\n")
    }
}

// ---------------------------------------------------------------------------
// Process control
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
struct ServiceProcess {
    pid: u32,
    pidfd: std::os::fd::OwnedFd,
}

#[cfg(target_os = "linux")]
impl ServiceProcess {
    fn open(pid: u32, recorded_start: Option<u64>) -> Result<Self, String> {
        use std::os::fd::FromRawFd;

        let expected_start = recorded_start.ok_or_else(|| {
            "refusing to signal a legacy PID file without Linux start-time identity".to_string()
        })?;
        if crate::proc::read_start_time_ticks_pub(pid) != Some(expected_start) {
            return Err("service process exited or its PID was recycled".to_string());
        }
        let raw_fd =
            unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) as libc::c_int };
        if raw_fd < 0 {
            return Err(format!(
                "pidfd_open({pid}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let pidfd = unsafe { std::os::fd::OwnedFd::from_raw_fd(raw_fd) };
        if crate::proc::read_start_time_ticks_pub(pid) != Some(expected_start) {
            return Err("service process changed identity while opening pidfd".to_string());
        }
        Ok(Self { pid, pidfd })
    }

    /// Returns true when the signal was delivered, false if the process
    /// already exited. A pidfd can never target a later process that reused
    /// the numeric PID.
    fn send_signal(&self, signal: libc::c_int) -> Result<bool, String> {
        use std::os::fd::AsRawFd;

        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.pidfd.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if result == 0 {
            return Ok(true);
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(false)
        } else {
            Err(format!(
                "pidfd_send_signal({}, {signal}) failed: {error}",
                self.pid
            ))
        }
    }

    fn terminate(&self) -> Result<bool, String> {
        self.send_signal(libc::SIGTERM)
    }

    fn force_kill(&self) -> Result<bool, String> {
        self.send_signal(libc::SIGKILL)
    }

    fn wait_for_exit(&self, timeout: Duration) -> Result<bool, String> {
        use std::os::fd::AsRawFd;

        let deadline = Instant::now() + timeout;
        let mut descriptor = libc::pollfd {
            fd: self.pidfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
            descriptor.revents = 0;
            let result = unsafe { libc::poll(&mut descriptor, 1, timeout_ms) };
            if result > 0 {
                if descriptor.revents & (libc::POLLIN | libc::POLLHUP) != 0 {
                    return Ok(true);
                }
                return Err(format!(
                    "poll pidfd for {} returned unexpected events {:#x}",
                    self.pid, descriptor.revents
                ));
            }
            if result == 0 {
                return Ok(false);
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(format!("poll pidfd for {} failed: {error}", self.pid));
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct ServiceProcess;

#[cfg(not(target_os = "linux"))]
impl ServiceProcess {
    fn open(_pid: u32, _recorded_start: Option<u64>) -> Result<Self, String> {
        Err("safe service signaling requires Linux pidfd support".to_string())
    }

    fn terminate(&self) -> Result<bool, String> {
        Err("safe service signaling requires Linux pidfd support".to_string())
    }

    fn force_kill(&self) -> Result<bool, String> {
        Err("safe service signaling requires Linux pidfd support".to_string())
    }

    fn wait_for_exit(&self, _timeout: Duration) -> Result<bool, String> {
        Err("safe service signaling requires Linux pidfd support".to_string())
    }
}

/// Most bytes kept from each hook output stream. Older bytes are dropped
/// while the stream keeps being read.
const MAX_HOOK_OUTPUT_BYTES: usize = 64 * 1024;
/// How long a finished hook's output is still collected when something it
/// started keeps the pipes open.
const HOOK_OUTPUT_GRACE: Duration = Duration::from_secs(1);
/// How long to wait for a killed hook to be reaped before its standby
/// reaper takes it over.
const HOOK_REAP_GRACE: Duration = Duration::from_secs(2);
/// How often an output reader looks at its stop request while idle.
#[cfg(unix)]
const HOOK_READ_POLL_MS: libc::c_int = 100;
/// How long to wait for a stopped output reader to finish.
const HOOK_READER_STOP_GRACE: Duration = Duration::from_millis(500);

#[cfg(unix)]
trait HookPipe: std::io::Read + std::os::unix::io::AsRawFd + Send + 'static {}
#[cfg(unix)]
impl<T: std::io::Read + std::os::unix::io::AsRawFd + Send + 'static> HookPipe for T {}
#[cfg(not(unix))]
trait HookPipe: std::io::Read + Send + 'static {}
#[cfg(not(unix))]
impl<T: std::io::Read + Send + 'static> HookPipe for T {}

#[derive(Default)]
struct HookCapture {
    data: Vec<u8>,
    truncated: bool,
    /// Why reading stopped early, if it failed.
    error: Option<String>,
}

/// One hook output stream, read on its own thread so the hook can never
/// block on a full pipe. Only the last `MAX_HOOK_OUTPUT_BYTES` are kept.
/// The thread ends at end-of-stream, on a read error, or when asked to
/// stop; ending closes this side of the pipe. On Unix the stop request is
/// noticed within `HOOK_READ_POLL_MS` even while a leftover process keeps
/// the pipe open; elsewhere it is noticed only after the next read returns.
struct HookStream {
    capture: std::sync::Arc<std::sync::Mutex<HookCapture>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Disconnects when the reader thread has ended.
    done: std::sync::mpsc::Receiver<()>,
}

impl HookStream {
    fn start<R: HookPipe>(mut source: R) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicBool, Ordering};

        let capture = std::sync::Arc::new(std::sync::Mutex::new(HookCapture::default()));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (finished, done) = std::sync::mpsc::channel::<()>();
        let shared = std::sync::Arc::clone(&capture);
        let stop_requested = std::sync::Arc::clone(&stop);
        std::thread::Builder::new()
            .name("service-hook-output".into())
            .spawn(move || {
                let _finished = finished;
                let fail = |error: std::io::Error| {
                    shared
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .error = Some(error.to_string());
                };
                let mut chunk = [0u8; 8192];
                loop {
                    if stop_requested.load(Ordering::Relaxed) {
                        break;
                    }
                    #[cfg(unix)]
                    {
                        // Wait for data with a short limit so the stop
                        // request is always seen; a read after this never
                        // blocks.
                        let mut ready = libc::pollfd {
                            fd: source.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        let polled = unsafe { libc::poll(&mut ready, 1, HOOK_READ_POLL_MS) };
                        if polled == 0 {
                            continue;
                        }
                        if polled < 0 {
                            let error = std::io::Error::last_os_error();
                            if error.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            fail(error);
                            break;
                        }
                    }
                    match source.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(read) => {
                            let mut capture =
                                shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            capture.data.extend_from_slice(&chunk[..read]);
                            if capture.data.len() > MAX_HOOK_OUTPUT_BYTES * 2 {
                                let excess = capture.data.len() - MAX_HOOK_OUTPUT_BYTES;
                                capture.data.drain(..excess);
                                capture.truncated = true;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            fail(e);
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            capture,
            stop,
            done,
        })
    }

    /// Wait until the stream ends or `deadline` passes, whichever is first.
    fn wait_until(&self, deadline: Instant) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        // Nothing is ever sent; the channel only disconnects when the
        // reader thread ends.
        let _ = self.done.recv_timeout(remaining);
    }

    /// Tell the reader thread to stop reading and release the pipe.
    fn request_stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// The retained text, whether earlier output was dropped, and the read
    /// error if reading failed.
    fn snapshot(&self) -> (String, bool, Option<String>) {
        let capture = self
            .capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let start = capture.data.len().saturating_sub(MAX_HOOK_OUTPUT_BYTES);
        let truncated = capture.truncated || start > 0;
        (
            String::from_utf8_lossy(&capture.data[start..]).into_owned(),
            truncated,
            capture.error.clone(),
        )
    }
}

impl Drop for HookStream {
    /// No reader thread outlives the hook call that started it.
    fn drop(&mut self) {
        self.request_stop();
    }
}

/// Kill a hook that is still running. On Unix the hook leads its own
/// process group, so everything it started in that group goes with it and
/// nothing outside the group is touched. The hook has not been reaped yet,
/// so its PID (and group ID) cannot have been reused. The hook itself is
/// always signalled directly as well, in case the group signal failed.
fn kill_hook(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = child.id() as libc::pid_t;
        if group > 1 {
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
        }
    }
    // Fails only when the hook has already exited, which the reaping
    // that always follows then observes.
    let _ = child.kill();
}

/// True when there is no child left for this process to reap (it was
/// already collected), so retrying can never succeed.
fn hook_already_reaped(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ECHILD)
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

/// Kill a hook and try once to reap it. Returns true once nothing is left
/// to reap.
fn try_reap_hook(child: &mut std::process::Child) -> bool {
    kill_hook(child);
    match child.try_wait() {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(e) => hook_already_reaped(&e),
    }
}

/// What a hook's standby reaper has been told to do.
enum ReaperOrder {
    /// Nothing yet: the hook is still running.
    Standby,
    /// The hook was reaped by its caller; the reaper is not needed.
    Dismissed,
    /// Take over this killed hook and reap it.
    Reap(std::process::Child),
}

/// The reaper thread of exactly one hook. It is started before the hook
/// itself, so a hook that had to be killed can always be handed to a thread
/// that already exists, whatever the system allows at that later moment.
/// The thread serves only its own hook: it ends as soon as that hook is
/// reaped, or at once when the hook needed no reaper, and never waits on
/// any other hook.
struct HookReaper {
    order: std::sync::Arc<(std::sync::Mutex<ReaperOrder>, std::sync::Condvar)>,
}

impl HookReaper {
    fn start() -> std::io::Result<Self> {
        let order = std::sync::Arc::new((
            std::sync::Mutex::new(ReaperOrder::Standby),
            std::sync::Condvar::new(),
        ));
        let shared = std::sync::Arc::clone(&order);
        std::thread::Builder::new()
            .name("service-hook-reaper".into())
            .spawn(move || {
                let (lock, signal) = &*shared;
                let mut order = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let mut child = loop {
                    match std::mem::replace(&mut *order, ReaperOrder::Standby) {
                        ReaperOrder::Standby => {
                            order = signal
                                .wait(order)
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                        }
                        ReaperOrder::Dismissed => return,
                        ReaperOrder::Reap(child) => break child,
                    }
                };
                drop(order);
                while !try_reap_hook(&mut child) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            })?;
        Ok(Self { order })
    }

    fn give(&self, order: ReaperOrder) {
        let (lock, signal) = &*self.order;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = order;
        signal.notify_one();
    }

    /// Take a hook that must not keep running out of service: kill it and
    /// reap it. The caller waits at most `HOOK_REAP_GRACE`; a hook still
    /// unreaped by then is handed to the standby reaper, which keeps
    /// killing and waiting until it is reaped.
    fn retire(&self, mut child: std::process::Child) {
        let deadline = Instant::now() + HOOK_REAP_GRACE;
        loop {
            if try_reap_hook(&mut child) {
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.give(ReaperOrder::Reap(child));
    }
}

impl Drop for HookReaper {
    /// Release the standby thread when the hook never needed it. A hook
    /// already handed over is left with the reaper.
    fn drop(&mut self) {
        let (lock, signal) = &*self.order;
        let mut order = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(*order, ReaperOrder::Standby) {
            *order = ReaperOrder::Dismissed;
            signal.notify_one();
        }
    }
}

/// Run a lifecycle hook command and return structured result.
/// Hooks run synchronously with a wall-clock timeout — a hung
/// `pre_start` / `pre_stop` / `checkpoint_cmd` / `post_stop` used
/// to deadlock the entire service-management surface (and via
/// `cmd_stop_all`, the whole shutdown) because the call was
/// `Command::output()` with no deadline. Both output streams are read
/// while the hook runs, so a chatty hook cannot stall on a full pipe, and
/// only a bounded tail of each is kept. On timeout the hook's process
/// group is killed and the hook reaped; collecting output never waits
/// longer than a short grace, even if a process the hook left behind
/// still holds the pipes.
fn run_hook(hook_name: &str, command: &str, timeout_secs: u64) -> Value {
    let start = Instant::now();
    // The reaper must exist before the hook does: a hook is only started
    // when something is already in place to reap it.
    let reaper = match HookReaper::start() {
        Ok(reaper) => reaper,
        Err(e) => {
            return json!({
                "step": hook_name,
                "status": "error",
                "error": format!("cannot start hook reaper: {e}"),
                "duration_ms": start.elapsed().as_millis() as u64,
            });
        }
    };
    let shell_cmd = build_shell_command(command);
    let mut hook = Command::new(&shell_cmd.0);
    hook.args(&shell_cmd.1)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        hook.process_group(0);
    }
    let spawn_result = hook.spawn();

    let mut child = match spawn_result {
        Ok(c) => c,
        Err(e) => {
            return json!({
                "step": hook_name,
                "status": "error",
                "error": e.to_string(),
                "duration_ms": start.elapsed().as_millis() as u64,
            });
        }
    };

    let readers = match (child.stdout.take(), child.stderr.take()) {
        (Some(out), Some(err)) => {
            HookStream::start(out).and_then(|out| HookStream::start(err).map(|err| (out, err)))
        }
        _ => Err(std::io::Error::other("hook output pipes unavailable")),
    };
    let (stdout_stream, stderr_stream) = match readers {
        Ok(streams) => streams,
        Err(e) => {
            reaper.retire(child);
            return json!({
                "step": hook_name,
                "status": "error",
                "error": format!("cannot read hook output: {e}"),
                "duration_ms": start.elapsed().as_millis() as u64,
            });
        }
    };

    // Poll for the child to exit while honouring the deadline.
    // `try_wait` is non-blocking; this loop keeps the parent
    // responsive without burning CPU.
    let deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(1, MAX_WAIT_SECS));
    let waited = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(Some(status)),
            Ok(None) => {
                if Instant::now() >= deadline {
                    break Ok(None);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => break Err(e),
        }
    };
    // `None` means the hook ran out of time and was killed.
    let exit_status = match waited {
        Ok(Some(status)) => Some(status),
        Ok(None) => {
            reaper.retire(child);
            None
        }
        Err(e) => {
            reaper.retire(child);
            return json!({
                "step": hook_name,
                "status": "error",
                "error": format!("wait failed: {e}"),
                "duration_ms": start.elapsed().as_millis() as u64,
            });
        }
    };

    // Collect what the hook wrote. Once the grace is over the readers are
    // stopped, so nothing started for this hook stays behind even when a
    // process the hook left running still holds the pipes.
    let output_deadline = Instant::now() + HOOK_OUTPUT_GRACE;
    stdout_stream.wait_until(output_deadline);
    stderr_stream.wait_until(output_deadline);
    stdout_stream.request_stop();
    stderr_stream.request_stop();
    let stop_deadline = Instant::now() + HOOK_READER_STOP_GRACE;
    stdout_stream.wait_until(stop_deadline);
    stderr_stream.wait_until(stop_deadline);
    let (stdout, stdout_truncated, stdout_error) = stdout_stream.snapshot();
    let (stderr, stderr_truncated, stderr_error) = stderr_stream.snapshot();
    let duration_ms = start.elapsed().as_millis() as u64;

    // Output that could not be read is an error, as it was when the hook's
    // output was collected in one call, whatever the exit status.
    if let Some(e) = stdout_error.or(stderr_error) {
        return json!({
            "step": hook_name,
            "status": "error",
            "error": format!("wait_with_output failed: {e}"),
            "duration_ms": duration_ms,
        });
    }

    let mut result = match exit_status {
        None => json!({
            "step": hook_name,
            "status": "timeout",
            "timeout_secs": timeout_secs,
            "stdout": stdout.trim(),
            "stderr": stderr.trim(),
            "duration_ms": duration_ms,
        }),
        Some(status) => json!({
            "step": hook_name,
            "status": if status.success() { "ok" } else { "failed" },
            "exit_code": status.code(),
            "stdout": stdout.trim(),
            "stderr": stderr.trim(),
            "duration_ms": duration_ms,
        }),
    };
    if stdout_truncated {
        result["stdout_truncated"] = json!(true);
    }
    if stderr_truncated {
        result["stderr_truncated"] = json!(true);
    }
    result
}

/// Build the shell command tuple (program, args) for running a hook command.
/// Uses `sh -c` on Unix, `cmd /c` on Windows.
fn build_shell_command(command: &str) -> (String, Vec<String>) {
    #[cfg(unix)]
    {
        ("sh".into(), vec!["-c".into(), command.into()])
    }
    #[cfg(not(unix))]
    {
        ("cmd".into(), vec!["/c".into(), command.into()])
    }
}

/// Wait for the identity-pinned process to exit using pidfd readiness.
fn wait_for_exit(process: &ServiceProcess, timeout_secs: u64) -> Result<bool, String> {
    process.wait_for_exit(Duration::from_secs(timeout_secs))
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    match command {
        "start" => cmd_start(args),
        "stop" => cmd_stop(args),
        "stop-all" => cmd_stop_all(args),
        "restart" => cmd_restart(args),
        "status" => cmd_status(args),
        "health" => cmd_health(args),
        "list" => cmd_list(args),
        "logs" => cmd_logs(args),
        "register" => cmd_register(args),
        _ => Err(format!("unknown service command: {command}")),
    }
}

fn require_service(name: &str) -> Result<(), String> {
    require_or_json(Verb::SYS_SERVICE, Scope::name(name)).map_err(|v| v.to_string())
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Start a service by name.
/// Sequence: pre_start → spawn → health-wait → post_start
fn cmd_start(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service start <name>")?;
    require_service(name)?;
    let _lifecycle_lock = ServiceLifecycleLock::acquire(name)?;
    cmd_start_locked(args)
}

fn cmd_start_locked(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service start <name>")?;
    let def = find_service(name)?;

    // Check if already running. Use the start-time-qualified
    // identity check so a recycled pid (pid file from a crashed
    // service that exited and had its pid reused) doesn't masquerade
    // as "already running".
    if let Some((pid, start_time)) = read_pid(name) {
        if crate::proc::is_alive_with_start_time(pid, start_time) {
            let (healthy, health_error) = health_report(probe_service_health(&def));
            let mut result = json!({
                "name": name,
                "status": "already_running",
                "pid": pid,
                "healthy": healthy,
            });
            if let Some(reason) = health_error {
                result["health_error"] = json!(reason);
            }
            return Ok(result);
        }
    }

    let mut steps: Vec<Value> = Vec::new();
    let hooks = def.lifecycle.as_ref();

    // 1. Run pre_start hook (if configured)
    if let Some(cmd) = hooks.and_then(|h| h.pre_start.as_ref()) {
        let result = run_hook("pre_start", cmd, 60);
        let failed = result.get("status").and_then(|s| s.as_str()) != Some("ok");
        steps.push(result);
        if failed {
            return Ok(json!({
                "name": name,
                "status": "pre_start_failed",
                "steps": steps,
            }));
        }
    }

    // 2. Start the service process
    // Ensure runtime directory exists
    let rt_dir = service_runtime_dir(name);
    let _ = fs::create_dir_all(&rt_dir);

    // Prepare log file
    let log = log_path(name);
    let log_file = fs::File::create(&log).map_err(|e| format!("failed to create log file: {e}"))?;
    let log_err = log_file
        .try_clone()
        .map_err(|e| format!("failed to clone log file: {e}"))?;

    // Parse command — quote-aware splitter so service definitions can
    // express arguments containing spaces / shell metacharacters.
    // E.g.:
    //   "node server.js --root /api/v1 --message \"hello world\""
    // The previous `split_whitespace()` would treat `\"hello` and
    // `world\"` as two args, breaking ANY service whose argv carried
    // a quoted token. See `parse_command` for the supported syntax.
    let parts: Vec<String> = parse_command(&def.command)
        .map_err(|e| format!("service {name}: invalid command syntax: {e}"))?;
    if parts.is_empty() {
        return Err(format!("service {name} has empty command"));
    }

    let mut cmd = Command::new(&parts[0]);
    if parts.len() > 1 {
        cmd.args(&parts[1..]);
    }

    // Set working directory
    if let Some(ref workdir) = def.workdir {
        let wd = PathBuf::from(workdir);
        if wd.is_dir() {
            cmd.current_dir(&wd);
        } else {
            return Err(format!("workdir does not exist: {workdir}"));
        }
    }

    // Set environment variables
    for (k, v) in &def.env {
        cmd.env(k, v);
    }

    // Inject credentials as environment variables
    let mut injected_creds: Vec<String> = Vec::new();
    for cred_name in &def.credentials {
        match crate::credential::run("load", std::slice::from_ref(cred_name)) {
            Ok(v) => {
                if let Some(val) = v["value"].as_str() {
                    cmd.env(cred_name, val);
                    injected_creds.push(cred_name.clone());
                }
            }
            Err(e) => {
                steps.push(json!({
                    "step": "credential_load",
                    "credential": cred_name,
                    "status": "failed",
                    "error": e,
                }));
            }
        }
    }

    cmd.stdin(Stdio::null());
    cmd.stdout(log_file);
    cmd.stderr(log_err);

    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to start service {name}: {e}"))?;

    let pid = child.id();
    write_pid(name, pid);

    // Reap the child in a background thread. The previous
    // `std::mem::forget(child)` left every exited service as a
    // <defunct> entry in the yu parent's process table — long-
    // running yu daemons gradually consumed pid_max. The reaper
    // thread blocks on `wait()` and then drops, releasing the kernel
    // entry. The service still runs detached from the yu
    // foreground; we just don't leak the slot when it dies.
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });

    steps.push(json!({
        "step": "spawn",
        "status": "ok",
        "pid": pid,
    }));

    // 3. If health check is configured, wait for it to pass
    let mut health_error: Option<String> = None;
    let healthy = if health_check_target(&def).is_some() {
        let grace = def.health.as_ref().map_or(0, |h| h.start_grace_secs);
        let polls = grace.saturating_mul(2); // poll every 500ms
        let mut ready = false;
        let health_start = Instant::now();
        for _ in 0..polls {
            std::thread::sleep(std::time::Duration::from_millis(500));
            match probe_service_health(&def) {
                HealthProbe::Healthy => {
                    ready = true;
                    break;
                }
                // The check cannot be run here, so waiting longer cannot
                // show the service healthy or unhealthy.
                HealthProbe::Unavailable(reason) => {
                    health_error = Some(reason);
                    break;
                }
                HealthProbe::Unhealthy | HealthProbe::NotConfigured => {}
            }
        }
        let mut step = json!({
            "step": "health_wait",
            "status": if ready {
                "healthy"
            } else if health_error.is_some() {
                "unavailable"
            } else {
                "timeout"
            },
            "duration_ms": health_start.elapsed().as_millis() as u64,
        });
        if let Some(ref reason) = health_error {
            step["error"] = json!(reason);
        }
        steps.push(step);
        if health_error.is_some() {
            None
        } else {
            Some(ready)
        }
    } else {
        None
    };

    // 4. Run post_start hook (if configured and service is healthy or no health check)
    let should_run_post = match healthy {
        Some(false) => false, // health check timed out — don't run post_start
        // Health is unknown because the check could not be run: the service
        // was not shown healthy, so post_start does not run either.
        _ => health_error.is_none(),
    };
    if should_run_post {
        if let Some(cmd) = hooks.and_then(|h| h.post_start.as_ref()) {
            let result = run_hook("post_start", cmd, 60);
            steps.push(result);
        }
    }

    let status = match healthy {
        Some(true) => "running",
        Some(false) => "starting",
        None => "running",
    };

    let mut result = json!({
        "name": name,
        "status": status,
        "pid": pid,
        "healthy": healthy,
        "log": log.to_string_lossy(),
        "steps": steps,
    });
    if let Some(reason) = health_error {
        result["health_error"] = json!(reason);
    }
    if !injected_creds.is_empty() {
        result["credentials_injected"] = json!(injected_creds);
    }
    Ok(result)
}

/// Graceful stop a service by name.
/// Sequence: checkpoint → pre_stop → drain → SIGTERM → wait → SIGKILL → post_stop → clear PID
///
/// **PID-recycle safety:** before issuing any signal we verify the
/// pid on file still identifies the process we originally spawned by
/// comparing the recorded `starttime` (clock ticks) against
/// `/proc/<pid>/stat` field 22, then open a Linux pidfd and re-check
/// the start time. All later liveness checks and signals use that pidfd,
/// which remains bound to the original process even if the numeric PID
/// is later reused. Legacy pid files without start-time identity are
/// refused rather than signalled.
fn cmd_stop(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service stop <name>")?;
    require_service(name)?;
    let _lifecycle_lock = ServiceLifecycleLock::acquire(name)?;
    cmd_stop_locked(args)
}

fn cmd_stop_locked(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service stop <name>")?;

    let (pid, recorded_start) = read_pid(name)
        .ok_or_else(|| format!("service {name} is not running (no PID file)"))?;

    let expected_start = recorded_start.ok_or_else(|| {
        format!(
            "refusing to stop service {name}: legacy PID file has no start-time identity"
        )
    })?;
    let current_start = crate::proc::read_start_time_ticks_pub(pid);
    if current_start != Some(expected_start) {
        if current_start.is_none() && is_alive(pid) {
            return Err(format!(
                "refusing to stop service {name}: cannot verify /proc/{pid}/stat"
            ));
        }
        clear_pid(name);
        let reason = if is_alive(pid) {
            // PID is alive but starttime mismatches → recycled.
            "pid_recycled"
        } else {
            // Genuinely dead, pid file was just stale.
            "stale_pid_file"
        };
        return Ok(json!({
            "name": name,
            "status": reason,
            "pid": pid,
            "note": "no signal was sent; stale PID file cleared",
        }));
    }
    let process = match ServiceProcess::open(pid, Some(expected_start)) {
        Ok(process) => process,
        Err(error) => {
            let current_start = crate::proc::read_start_time_ticks_pub(pid);
            if current_start != Some(expected_start) {
                if current_start.is_none() && is_alive(pid) {
                    return Err(format!(
                        "refusing to stop service {name}: {error}; process identity is unreadable"
                    ));
                }
                clear_pid(name);
                return Ok(json!({
                    "name": name,
                    "status": if current_start.is_some() { "pid_recycled" } else { "already_exited" },
                    "pid": pid,
                    "note": "no signal was sent; stale PID file cleared",
                }));
            }
            return Err(format!("refusing to stop service {name}: {error}"));
        }
    };

    let def = find_service(name).ok();
    let hooks = def.as_ref().and_then(|d| d.lifecycle.as_ref());

    let drain_timeout = hooks
        .map(|h| h.drain_timeout_secs)
        .unwrap_or(default_drain_timeout());
    let stop_timeout = hooks
        .map(|h| h.stop_timeout_secs)
        .unwrap_or(default_stop_timeout());

    let mut steps: Vec<Value> = Vec::new();

    // 1. Run checkpoint_cmd (if configured)
    if let Some(cmd) = hooks.and_then(|h| h.checkpoint_cmd.as_ref()) {
        steps.push(run_hook("checkpoint", cmd, stop_timeout));
    }

    // 2. Run pre_stop hook (if configured)
    if let Some(cmd) = hooks.and_then(|h| h.pre_stop.as_ref()) {
        steps.push(run_hook("pre_stop", cmd, stop_timeout));
    }

    // 3. Wait drain_timeout_secs (drain period)
    if drain_timeout > 0 {
        let drain_start = Instant::now();
        std::thread::sleep(Duration::from_secs(drain_timeout));
        steps.push(json!({
            "step": "drain",
            "duration_ms": drain_start.elapsed().as_millis() as u64,
        }));
    }

    // 4. Send SIGTERM through the identity-pinned pidfd.
    let term_sent = process.terminate()?;
    steps.push(json!({
        "step": "sigterm",
        "status": if term_sent { "sent" } else { "already_exited" },
    }));

    // 5. Wait stop_timeout_secs for process to exit
    let wait_start = Instant::now();
    let exited = wait_for_exit(&process, stop_timeout)?;
    let wait_duration = wait_start.elapsed().as_millis() as u64;

    if exited {
        steps.push(json!({
            "step": "wait_exit",
            "status": "exited",
            "duration_ms": wait_duration,
        }));
    } else {
        // 6. If still alive after stop_timeout → send SIGKILL
        let kill_sent = process.force_kill()?;
        steps.push(json!({
            "step": "wait_exit",
            "status": "timeout",
            "duration_ms": wait_duration,
        }));
        steps.push(json!({
            "step": "sigkill",
            "status": if kill_sent { "sent" } else { "already_exited" },
        }));
        if !wait_for_exit(&process, 2)? {
            return Err(format!(
                "service {name} did not exit after SIGKILL; PID file retained"
            ));
        }
    }

    // 7. Run post_stop hook (if configured)
    if let Some(cmd) = hooks.and_then(|h| h.post_stop.as_ref()) {
        steps.push(run_hook("post_stop", cmd, stop_timeout));
    }

    // 8. Clear PID file
    clear_pid(name);

    // 9. Return structured JSON with status of each step
    Ok(json!({
        "name": name,
        "status": "stopped",
        "pid": pid,
        "steps": steps,
    }))
}

/// Restart a service (stop then start).
fn cmd_restart(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service restart <name>")?;
    require_service(name)?;
    let _lifecycle_lock = ServiceLifecycleLock::acquire(name)?;

    if let Err(error) = cmd_stop_locked(args) {
        if !error.contains("is not running (no PID file)") {
            return Err(format!("restart aborted because stop failed: {error}"));
        }
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    cmd_start_locked(args)
}

/// Stop all running services in reverse dependency order.
/// If service B depends_on service A, stop B first, then A.
fn cmd_stop_all(_args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::SYS_SERVICE, Scope::wild()).map_err(|v| v.to_string())?;
    let services = discover_services();

    // Build the shutdown order: reverse dependency (dependents first, then dependencies).
    let order = reverse_dependency_order(&services);

    // Filter to only running services. Use the identity-qualified
    // aliveness check so recycled pids are not treated as live.
    let running: Vec<String> = order
        .into_iter()
        .filter(|name| {
            read_pid(name)
                .map(|(pid, st)| crate::proc::is_alive_with_start_time(pid, st))
                .unwrap_or(false)
        })
        .collect();

    let mut results: Vec<Value> = Vec::new();

    for name in &running {
        let result = cmd_stop(std::slice::from_ref(name));
        match result {
            Ok(v) => results.push(v),
            Err(e) => results.push(json!({
                "name": name,
                "status": "error",
                "error": e,
            })),
        }
    }

    let count = results.len();
    Ok(json!({
        "command": "stop-all",
        "stopped": count,
        "results": results,
    }))
}

/// Compute reverse dependency order for shutdown.
/// Services that are depended upon should be stopped last.
fn reverse_dependency_order(services: &BTreeMap<String, ServiceDef>) -> Vec<String> {
    // Topological sort: dependencies first, then dependents.
    // For shutdown we reverse that: dependents first.
    let names: Vec<String> = services.keys().cloned().collect();
    let mut visited: BTreeMap<String, bool> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();

    fn visit(
        name: &str,
        services: &BTreeMap<String, ServiceDef>,
        visited: &mut BTreeMap<String, bool>,
        order: &mut Vec<String>,
    ) {
        if visited.contains_key(name) {
            return;
        }
        visited.insert(name.to_string(), true);
        // Visit dependencies first (they appear earlier in start order)
        if let Some(def) = services.get(name) {
            for dep in &def.depends_on {
                visit(dep, services, visited, order);
            }
        }
        order.push(name.to_string());
    }

    for name in &names {
        visit(name, services, &mut visited, &mut order);
    }

    // Reverse: dependents first for shutdown
    order.reverse();
    order
}

/// Show detailed status for a service.
fn cmd_status(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service status <name>")?;
    require_service(name)?;
    let def = find_service(name)?;

    let pid_pair = read_pid(name);
    let alive = pid_pair
        .map(|(p, st)| crate::proc::is_alive_with_start_time(p, st))
        .unwrap_or(false);
    let (healthy, health_error) = if alive {
        health_report(probe_service_health(&def))
    } else {
        (Some(false), None)
    };

    let mut result = json!({
        "name": name,
        "description": def.description,
        "running": alive,
        "healthy": healthy,
    });
    if let Some(reason) = health_error {
        result["health_error"] = json!(reason);
    }

    if let Some((p, _st)) = pid_pair {
        result["pid"] = json!(p);
    }

    // Include log tail
    let tail = read_log_tail(name, DEFAULT_LOG_TAIL);
    if !tail.is_empty() {
        result["log_tail"] = json!(tail);
    }

    Ok(result)
}

/// Health check a service, optionally auto-restarting if unhealthy.
///
/// A service without a health URL reports `"configured": false` with a null
/// `healthy` and is never restarted. A check that could not be run on this
/// machine is an error, not an unhealthy service.
fn cmd_health(args: &[String]) -> Result<Value, String> {
    let name = args.first().ok_or("usage: yu service health <name>")?;
    require_service(name)?;
    let def = find_service(name)?;
    let auto_restart = !args.contains(&"--no-restart".to_string());

    match probe_service_health(&def) {
        HealthProbe::NotConfigured => {
            return Ok(json!({
                "name": name,
                "healthy": null,
                "configured": false,
                "status": "not_configured",
                "hint": "no health check URL is configured for this service",
            }));
        }
        HealthProbe::Healthy => {
            return Ok(json!({
                "name": name,
                "healthy": true,
            }));
        }
        HealthProbe::Unavailable(reason) => {
            return Err(format!("health check for {name} could not be run: {reason}"));
        }
        HealthProbe::Unhealthy => {}
    }

    // Not healthy
    if auto_restart {
        let result = cmd_restart(args)?;
        let (now_healthy, health_error) = health_report(probe_service_health(&def));
        let mut outcome = json!({
            "name": name,
            "healthy": now_healthy,
            "action": "restarted",
            "restart_result": result,
        });
        if let Some(reason) = health_error {
            outcome["health_error"] = json!(reason);
        }
        return Ok(outcome);
    }

    Ok(json!({
        "name": name,
        "healthy": false,
        "hint": format!("Run: yu service restart {name}"),
    }))
}

/// List all discovered services with their current status.
fn cmd_list(_args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::SYS_SERVICE, Scope::wild()).map_err(|v| v.to_string())?;
    let services = discover_services();

    let list: Vec<Value> = services
        .values()
        .map(|def| {
            let pid_pair = read_pid(&def.name);
            let alive = pid_pair
                .map(|(p, st)| crate::proc::is_alive_with_start_time(p, st))
                .unwrap_or(false);
            let (healthy, health_error) = if alive {
                health_report(probe_service_health(def))
            } else {
                (None, None)
            };

            let mut entry = json!({
                "name": def.name,
                "description": def.description,
                "running": alive,
            });
            if let Some((p, _st)) = pid_pair {
                entry["pid"] = json!(p);
            }
            if let Some(h) = healthy {
                entry["healthy"] = json!(h);
            }
            if let Some(reason) = health_error {
                entry["health_error"] = json!(reason);
            }
            entry
        })
        .collect();

    let count = list.len();
    Ok(json!({
        "services": list,
        "count": count,
    }))
}

/// Show service logs.
fn cmd_logs(args: &[String]) -> Result<Value, String> {
    let name = args
        .first()
        .ok_or("usage: yu service logs <name> [--tail N]")?;
    require_service(name)?;

    let mut tail_n = DEFAULT_LOG_TAIL;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tail" if i + 1 < args.len() => {
                tail_n = args[i + 1]
                    .parse()
                    .map_err(|_| format!("invalid --tail value: {}", args[i + 1]))?;
                i += 2;
            }
            _ => i += 1,
        }
    }

    let log = log_path(name);
    if !log.is_file() {
        return Ok(json!({
            "name": name,
            "lines": [],
            "count": 0,
            "hint": "no log file found — service may not have been started yet",
        }));
    }

    let tail = read_log_tail(name, tail_n);
    let lines: Vec<&str> = tail.lines().collect();
    let count = lines.len();

    Ok(json!({
        "name": name,
        "lines": lines,
        "count": count,
    }))
}

/// Register a new service by creating a service.json in the services directory.
fn cmd_register(args: &[String]) -> Result<Value, String> {
    let mut name: Option<String> = None;
    let mut command: Option<String> = None;
    let mut workdir: Option<String> = None;
    let mut health_url: Option<String> = None;
    let mut description = String::new();

    // Lifecycle hook flags
    let mut pre_start: Option<String> = None;
    let mut post_start: Option<String> = None;
    let mut pre_stop: Option<String> = None;
    let mut post_stop: Option<String> = None;
    let mut drain_timeout: Option<u64> = None;
    let mut stop_timeout: Option<u64> = None;
    let mut checkpoint_cmd: Option<String> = None;
    let mut credentials: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" if i + 1 < args.len() => {
                name = Some(args[i + 1].clone());
                i += 2;
            }
            "--command" if i + 1 < args.len() => {
                command = Some(args[i + 1].clone());
                i += 2;
            }
            "--workdir" if i + 1 < args.len() => {
                workdir = Some(args[i + 1].clone());
                i += 2;
            }
            "--health-url" if i + 1 < args.len() => {
                health_url = Some(args[i + 1].clone());
                i += 2;
            }
            "--description" if i + 1 < args.len() => {
                description = args[i + 1].clone();
                i += 2;
            }
            "--pre-start" if i + 1 < args.len() => {
                pre_start = Some(args[i + 1].clone());
                i += 2;
            }
            "--post-start" if i + 1 < args.len() => {
                post_start = Some(args[i + 1].clone());
                i += 2;
            }
            "--pre-stop" if i + 1 < args.len() => {
                pre_stop = Some(args[i + 1].clone());
                i += 2;
            }
            "--post-stop" if i + 1 < args.len() => {
                post_stop = Some(args[i + 1].clone());
                i += 2;
            }
            "--drain-timeout" if i + 1 < args.len() => {
                drain_timeout = Some(
                    args[i + 1]
                        .parse()
                        .map_err(|_| format!("invalid --drain-timeout value: {}", args[i + 1]))?,
                );
                i += 2;
            }
            "--stop-timeout" if i + 1 < args.len() => {
                stop_timeout = Some(
                    args[i + 1]
                        .parse()
                        .map_err(|_| format!("invalid --stop-timeout value: {}", args[i + 1]))?,
                );
                i += 2;
            }
            "--checkpoint-cmd" if i + 1 < args.len() => {
                checkpoint_cmd = Some(args[i + 1].clone());
                i += 2;
            }
            "--credentials" if i + 1 < args.len() => {
                credentials = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .collect();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let name = name.ok_or("--name is required")?;
    let command = command.ok_or("--command is required")?;

    // Validate name: alphanumeric + hyphens only
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("service name must be alphanumeric (hyphens and underscores allowed)".into());
    }
    require_service(&name)?;

    let health = health_url.map(|url| HealthConfig {
        url: Some(url),
        interval_secs: default_interval(),
        timeout_secs: default_timeout(),
        start_grace_secs: default_grace(),
    });

    // Build lifecycle hooks if any lifecycle flag was provided
    let has_lifecycle = pre_start.is_some()
        || post_start.is_some()
        || pre_stop.is_some()
        || post_stop.is_some()
        || drain_timeout.is_some()
        || stop_timeout.is_some()
        || checkpoint_cmd.is_some();

    let lifecycle = if has_lifecycle {
        Some(LifecycleHooks {
            pre_start,
            post_start,
            pre_stop,
            post_stop,
            drain_timeout_secs: drain_timeout.unwrap_or_else(default_drain_timeout),
            stop_timeout_secs: stop_timeout.unwrap_or_else(default_stop_timeout),
            checkpoint_cmd,
        })
    } else {
        None
    };

    let def = ServiceDef {
        name: name.clone(),
        description,
        command,
        workdir,
        env: BTreeMap::new(),
        health,
        restart: default_restart(),
        depends_on: Vec::new(),
        credentials,
        lifecycle,
    };

    // Write service.json
    let svc_dir = services_dir().join(&name);
    let _ = fs::create_dir_all(&svc_dir);

    let manifest_path = svc_dir.join("service.json");
    let data = serde_json::to_string_pretty(&def)
        .map_err(|e| format!("failed to serialize service definition: {e}"))?;

    fs::write(&manifest_path, &data).map_err(|e| format!("failed to write service.json: {e}"))?;

    Ok(json!({
        "registered": name,
        "path": manifest_path.to_string_lossy(),
    }))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/service.rs"
    ));
}
