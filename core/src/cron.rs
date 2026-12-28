/// Agent-native cron scheduler for Yu OS.
///
/// Unlike traditional crond, this provides agent-native capabilities:
/// - Execution context: tier, scope, and credential injection
/// - Structured result capture: stdout/stderr tails, exit codes, durations
/// - Overlap protection: skip, queue, kill, or allow concurrent runs
/// - Runtime dynamic management: add/remove/enable/disable without config reload
///
/// Storage: `$YUOS_DATA_DIR/cron/jobs/<id>.json` for definitions,
///          `$YUOS_DATA_DIR/cron/logs/<id>/<timestamp>.json` for run history.
///
/// Commands:
///   add      — Register a cron job (--schedule, --command, --tier, --scope, etc.)
///   remove   — Remove a cron job by ID
///   list     — List all cron jobs with status and next run time
///   status   — Detailed status of a specific job
///   enable   — Enable a disabled job
///   disable  — Disable a job without removing it
///   logs     — View execution history for a job (--limit N)
///   run      — Manually trigger a job immediately
///   tick     — Process all due jobs (called by scheduler every minute)
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

use crate::caps::{require_or_json, Cap, CapSet, Role, Scope, Verb};
use crate::i18n::tr;
use chrono::Timelike;

const DEFAULT_TIMEOUT_SECS: u64 = 300;
const MAX_TIMEOUT_SECS: u64 = 86_400;

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

struct CronSessionGuard {
    id: String,
    uid: u32,
}

impl Drop for CronSessionGuard {
    fn drop(&mut self) {
        crate::proc::deregister_session_for_owner(&self.id, self.uid);
    }
}

fn failed_run(
    started_at: &str,
    start: &chrono::DateTime<chrono::Utc>,
    error: &str,
) -> CronRunResult {
    let end = chrono::Utc::now();
    CronRunResult {
        started_at: started_at.to_string(),
        finished_at: Some(format_time(&end)),
        exit_code: None,
        status: "failed".to_string(),
        stdout_tail: None,
        stderr_tail: Some(error.to_string()),
        duration_ms: Some(end.signed_duration_since(*start).num_milliseconds().max(0) as u64),
        run_id: None,
        pid: None,
        pid_start_time_ticks: None,
    }
}

#[cfg(unix)]
fn apply_cron_identity(
    command: &mut std::process::Command,
    uid: u32,
    home: &std::path::Path,
    credential_fds: &[std::os::unix::io::RawFd],
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;

    let metadata =
        fs::metadata(home).map_err(|error| format!("inspect cron owner home: {error}"))?;
    if metadata.uid() != uid {
        return Err("cron owner home uid mismatch".to_string());
    }
    let gid = primary_gid(uid)?;
    let euid = unsafe { libc::geteuid() as u32 };
    if euid != 0 && euid != uid {
        return Err(format!("cannot run cron owner uid {uid} as uid {euid}"));
    }
    let parent = unsafe { libc::getpid() };
    let credential_fds = credential_fds.to_vec();
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            for fd in &credential_fds {
                let flags = libc::fcntl(*fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(*fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if euid == 0 {
                // Reset OOM score so scheduled user scripts never inherit yuosd's -900 protection.
                let fd = libc::open(
                    c"/proc/self/oom_score_adj".as_ptr(),
                    libc::O_WRONLY | libc::O_CLOEXEC,
                );
                if fd >= 0 {
                    let _ = libc::write(fd, b"0".as_ptr().cast(), 1);
                    libc::close(fd);
                }
                if libc::setgroups(0, std::ptr::null()) != 0
                    || libc::setgid(gid) != 0
                    || libc::setuid(uid) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "cron scheduler exited during spawn",
                ));
            }
            Ok(())
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_cron_identity(
    _command: &mut std::process::Command,
    _uid: u32,
    _home: &std::path::Path,
    _credential_fds: &[i32],
) -> Result<(), String> {
    Err("cron owner isolation requires Unix".to_string())
}

#[cfg(unix)]
fn primary_gid(uid: u32) -> Result<u32, String> {
    const SIZE: usize = 16 * 1024;
    let mut buffer = vec![0 as libc::c_char; SIZE];
    let mut passwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let code = unsafe {
        libc::getpwuid_r(
            uid,
            &mut passwd,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut result,
        )
    };
    if code != 0 || result.is_null() {
        return Err(format!("passwd lookup failed for uid {uid}"));
    }
    Ok(passwd.pw_gid)
}

fn validated_owner_home(uid: u32, recorded: Option<&str>) -> Result<PathBuf, String> {
    let configured = crate::paths::verified_home_for_uid(uid)?;
    if let Some(recorded) = recorded {
        let recorded = PathBuf::from(recorded)
            .canonicalize()
            .map_err(|error| format!("canonicalize recorded cron home: {error}"))?;
        if recorded != configured {
            return Err("cron owner home no longer matches the account database".to_string());
        }
    }
    Ok(configured)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CronJob {
    id: String,
    #[serde(default)]
    title: String,
    schedule: String,
    #[serde(default)]
    command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notify: Option<String>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    one_shot: bool,
    #[serde(default)]
    tier: Option<u8>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    credentials: Vec<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    overlap_policy: OverlapPolicy,
    #[serde(default)]
    timeout_secs: Option<u64>,
    created_at: String,
    #[serde(default)]
    last_run: Option<CronRunResult>,
    #[serde(default)]
    next_run: Option<String>,
    #[serde(default)]
    owner_uid: Option<u32>,
    #[serde(default)]
    owner_home: Option<String>,
    #[serde(default)]
    caps: Option<CapSet>,
    #[serde(default)]
    role: Option<Role>,
    /// Conversation every prompt run continues in: the one that created the
    /// job, or the job's own session created by its first run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    /// The job stops after this instant (RFC 3339, UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<String>,
}

impl CronJob {
    fn until_time(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        let until = chrono::DateTime::parse_from_rfc3339(self.until.as_deref()?).ok()?;
        Some(until.with_timezone(&chrono::Utc))
    }

    fn ended(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.until_time().is_some_and(|until| now > until)
    }

    fn next_run(&self) -> Option<String> {
        next_run_time_local(&self.schedule)
            .filter(|next| self.until_time().is_none_or(|until| *next <= until))
            .map(|next| format_time(&next))
    }

    fn is_agent_prompt(&self) -> bool {
        self.prompt
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
    }

    fn display_title(&self) -> &str {
        if !self.title.trim().is_empty() {
            self.title.trim()
        } else if !self.description.trim().is_empty() {
            self.description.trim()
        } else {
            &self.id
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
enum OverlapPolicy {
    #[default]
    Skip,
    Queue,
    Kill,
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CronRunResult {
    started_at: String,
    finished_at: Option<String>,
    exit_code: Option<i32>,
    status: String,
    stdout_tail: Option<String>,
    stderr_tail: Option<String>,
    duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    /// PID of the spawned shell. Recorded so that, on yu restart,
    /// `is_running` can decide whether a stale `status: "running"`
    /// row belongs to a still-live process or a crashed run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pid_start_time_ticks: Option<u64>,
}

struct CronOwner {
    uid: u32,
    home: String,
    caps: CapSet,
    role: Option<Role>,
    tier: Option<u8>,
}

fn current_owner() -> Result<CronOwner, String> {
    let session = crate::proc::current_session_info_for_caps()
        .ok_or_else(|| "cron changes require a registered session".to_string())?;
    let caps = session
        .caps
        .clone()
        .ok_or_else(|| "cron owner session has no capabilities".to_string())?;
    let uid = crate::paths::current_owner_uid_override().unwrap_or_else(|| {
        #[cfg(unix)]
        unsafe {
            libc::geteuid() as u32
        }
        #[cfg(not(unix))]
        {
            0
        }
    });
    if uid == 0 {
        return Err("cron jobs require a non-root owner".to_string());
    }
    let home = validated_owner_home(uid, None)?;
    Ok(CronOwner {
        uid,
        home: home.to_string_lossy().into_owned(),
        caps,
        role: session.role.as_deref().and_then(Role::parse),
        tier: session.tier,
    })
}

fn require_job_owner(job: &CronJob, uid: u32) -> Result<(), String> {
    match job.owner_uid {
        Some(owner_uid) if owner_uid == uid => Ok(()),
        Some(_) => Err(format!("cron job `{}` belongs to another user", job.id)),
        None => Err(format!("cron job `{}` has no trusted owner", job.id)),
    }
}

// ---------------------------------------------------------------------------
// Storage paths
// ---------------------------------------------------------------------------

fn cron_dir() -> PathBuf {
    crate::paths::data_dir().join("cron")
}

fn jobs_dir() -> PathBuf {
    cron_dir().join("jobs")
}

fn logs_dir() -> PathBuf {
    cron_dir().join("logs")
}

fn job_path(id: &str) -> PathBuf {
    jobs_dir().join(format!("{id}.json"))
}

fn job_logs_dir(id: &str) -> PathBuf {
    logs_dir().join(id)
}

// ---------------------------------------------------------------------------
// Cron expression parser
// ---------------------------------------------------------------------------

/// Check whether `schedule` (a 5-field cron expression) matches `time`.
///
/// Fields: minute hour day-of-month month day-of-week
///
/// Supported syntax per field:
///   `*`   — every value
///   `N`   — specific value
///   `*/N` — step (every N from min)
///   `N-M` — range (inclusive)
///   `N,M` — list (comma-separated; items can be values, ranges, or steps)
///
/// Day-of-month (field 3) and day-of-week (field 5) follow Vixie /
/// POSIX semantics: when both are restricted (non-`*`), the job runs
/// if **either** field matches the current day. When exactly one is
/// restricted, only that one applies. When both are `*`, every day
/// matches. This matches `cron(1)` on every mainstream Linux/BSD; the
/// previous AND-based logic silently desynchronised users who
/// imported a crontab written for vixie / systemd-cron.
fn cron_matches<Tz: chrono::TimeZone>(schedule: &str, time: &chrono::DateTime<Tz>) -> bool {
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    if fields.len() != 5 {
        return false;
    }

    use chrono::{Datelike, Timelike};

    if !field_matches(fields[0], time.minute(), 0, 59) {
        return false;
    }
    if !field_matches(fields[1], time.hour(), 0, 23) {
        return false;
    }
    if !field_matches(fields[3], time.month(), 1, 12) {
        return false;
    }

    // Day-of-month (field 2) and day-of-week (field 4) get the
    // Vixie OR-semantics treatment. A `*` is treated as "unrestricted"
    // — when both are `*` the combined day predicate is trivially
    // true; when exactly one is restricted, only that one matters;
    // when both are restricted, EITHER match makes the rule fire.
    let dom_field = fields[2];
    let dow_field = fields[4];
    let dom_wild = dom_field == "*";
    let dow_wild = dow_field == "*";

    let dom_ok = field_matches(dom_field, time.day(), 1, 31);
    let dow_ok = field_matches(dow_field, time.weekday().num_days_from_sunday(), 0, 6);

    match (dom_wild, dow_wild) {
        (true, true) => true,
        (false, true) => dom_ok,
        (true, false) => dow_ok,
        (false, false) => dom_ok || dow_ok,
    }
}

/// Check whether a single cron field matches the given `value`.
fn field_matches(field: &str, value: u32, min: u32, max: u32) -> bool {
    // A field can be a comma-separated list of items
    for item in field.split(',') {
        if item_matches(item, value, min, max) {
            return true;
        }
    }
    false
}

/// Match a single non-comma item: `*`, `*/N`, `N-M`, `N-M/S`, or `N`.
fn item_matches(item: &str, value: u32, min: u32, max: u32) -> bool {
    if item == "*" {
        return true;
    }

    // Step: */N or N-M/S
    if let Some((range_part, step_str)) = item.split_once('/') {
        let step: u32 = match step_str.parse() {
            Ok(s) if s > 0 => s,
            _ => return false,
        };
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((lo, hi)) = range_part.split_once('-') {
            match (lo.parse::<u32>(), hi.parse::<u32>()) {
                (Ok(l), Ok(h)) => (l, h),
                _ => return false,
            }
        } else {
            match range_part.parse::<u32>() {
                Ok(s) => (s, max),
                _ => return false,
            }
        };
        if value < start || value > end {
            return false;
        }
        return (value - start).is_multiple_of(step);
    }

    // Range: N-M
    if let Some((lo_str, hi_str)) = item.split_once('-') {
        return match (lo_str.parse::<u32>(), hi_str.parse::<u32>()) {
            (Ok(lo), Ok(hi)) => value >= lo && value <= hi,
            _ => false,
        };
    }

    // Exact value
    match item.parse::<u32>() {
        Ok(n) => value == n,
        _ => false,
    }
}

/// Compute the next time a cron schedule will fire, starting from `from`.
///
/// Forward-scans minute by minute for up to 31 days.
fn next_run_time<Tz: chrono::TimeZone>(
    schedule: &str,
    from: &chrono::DateTime<Tz>,
) -> Option<chrono::DateTime<Tz>> {
    use chrono::Duration;

    // Start from the next full minute after `from`
    let mut candidate = from
        .with_nanosecond(0)?
        .with_second(0)?
        .checked_add_signed(Duration::minutes(1))?;

    let limit = 31 * 24 * 60; // 31 days of minutes
    for _ in 0..limit {
        if cron_matches(schedule, &candidate) {
            return Some(candidate);
        }
        candidate = candidate.checked_add_signed(Duration::minutes(1))?;
    }
    None
}

fn next_run_time_local(schedule: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let now = chrono::Local::now();
    next_run_time(schedule, &now).map(|t| t.with_timezone(&chrono::Utc))
}

/// Upcoming local-time occurrences for the next `days` calendar days (including
/// today from 00:00 local time), capped at `max_items` to stay lightweight for
/// high-frequency schedules like `*/5 * * * *`.
fn upcoming_runs_local(
    schedule: &str,
    one_shot: bool,
    until: Option<chrono::DateTime<chrono::Utc>>,
    days: i64,
    max_items: usize,
) -> Vec<String> {
    use chrono::Duration;
    let now = chrono::Local::now();
    if one_shot {
        return next_run_time(schedule, &now)
            .map(|t| vec![t.format("%Y-%m-%dT%H:%M").to_string()])
            .unwrap_or_default();
    }
    let Some(mut cursor) = now
        .with_nanosecond(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.checked_add_signed(Duration::minutes(1)))
    else {
        return Vec::new();
    };
    let Some(mut end) = now.checked_add_signed(Duration::days(days)) else {
        return Vec::new();
    };
    if let Some(until) = until {
        end = end.min(until.with_timezone(&chrono::Local));
    }
    let mut out = Vec::new();
    while cursor <= end && out.len() < max_items {
        if cron_matches(schedule, &cursor) {
            out.push(cursor.format("%Y-%m-%dT%H:%M").to_string());
        }
        let Some(next) = cursor.checked_add_signed(Duration::minutes(1)) else {
            break;
        };
        cursor = next;
    }
    out
}

fn format_time(dt: &chrono::DateTime<chrono::Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// `--until`: an RFC 3339 instant, or `YYYY-MM-DD` for the end of that
/// local day.
fn parse_until(raw: &str) -> Result<chrono::DateTime<chrono::Utc>, String> {
    let raw = raw.trim();
    if let Ok(instant) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Ok(instant.with_timezone(&chrono::Utc));
    }
    chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .and_then(|day| day.and_hms_opt(23, 59, 59))
        .and_then(|end| end.and_local_timezone(chrono::Local).latest())
        .map(|end| end.with_timezone(&chrono::Utc))
        .ok_or_else(|| {
            "--until must be YYYY-MM-DD (end of that local day) or an RFC 3339 time".to_string()
        })
}

// ---------------------------------------------------------------------------
// Job I/O helpers
// ---------------------------------------------------------------------------

fn load_job(id: &str) -> Result<CronJob, String> {
    validate_id(id)?;
    let path = job_path(id);
    let data = crate::filelock::read_locked(&path)
        .map_err(|e| format!("failed to read job {id}: {e}"))?
        .ok_or_else(|| format!("cron job not found: {id}"))?;
    serde_json::from_str(&data).map_err(|e| format!("failed to parse job {id}: {e}"))
}

fn save_job(job: &CronJob) -> Result<(), String> {
    let data =
        serde_json::to_string_pretty(job).map_err(|e| format!("failed to serialize job: {e}"))?;
    crate::filelock::write_locked(&job_path(&job.id), &data)
        .map_err(|e| format!("failed to write job: {e}"))
}

fn create_job(job: &CronJob) -> Result<(), String> {
    let data =
        serde_json::to_string_pretty(job).map_err(|e| format!("failed to serialize job: {e}"))?;
    crate::filelock::update_locked::<_, String>(&job_path(&job.id), |existing| {
        if existing.is_some() {
            return Err(format!("cron job already exists: {}", job.id));
        }
        Ok(data)
    })
    .map_err(|error| error.to_string())
}

/// Atomic read-modify-write on a single cron job file. Eliminates
/// the lost-update race between concurrent `yu cron run X` and
/// `yu cron tick` invocations (the prior load_job + mutate +
/// save_job pattern would clobber whichever path finished writing
/// second).
fn update_job<F>(id: &str, transform: F) -> Result<CronJob, String>
where
    F: FnOnce(CronJob) -> Result<CronJob, String>,
{
    validate_id(id)?;
    let path = job_path(id);
    let captured: std::cell::RefCell<Option<CronJob>> = std::cell::RefCell::new(None);
    crate::filelock::update_locked::<_, String>(&path, |existing| {
        let raw = existing.ok_or_else(|| format!("cron job not found: {id}"))?;
        let job: CronJob =
            serde_json::from_str(&raw).map_err(|e| format!("failed to parse job {id}: {e}"))?;
        let next = transform(job)?;
        let data = serde_json::to_string_pretty(&next)
            .map_err(|e| format!("failed to serialize job: {e}"))?;
        *captured.borrow_mut() = Some(next);
        Ok(data)
    })
    .map_err(|e| e.to_string())?;
    captured
        .into_inner()
        .ok_or_else(|| "internal: update_job lost captured job".to_string())
}

fn list_all_jobs() -> Result<Vec<CronJob>, String> {
    let dir = jobs_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut jobs = Vec::new();
    let entries = fs::read_dir(&dir).map_err(|e| format!("failed to read jobs dir: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed to read dir entry: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let data = crate::filelock::read_locked(&path)
                .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
            if let Some(data) = data {
                if let Ok(job) = serde_json::from_str::<CronJob>(&data) {
                    jobs.push(job);
                }
            }
        }
    }
    jobs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(jobs)
}

fn save_run_log(job_id: &str, result: &CronRunResult) -> Result<(), String> {
    let mut filename = result.started_at.replace(':', "-");
    if let Some(run_id) = result.run_id.as_deref() {
        filename.push('-');
        filename.push_str(run_id);
    }
    let path = job_logs_dir(job_id).join(format!("{filename}.json"));
    let data = serde_json::to_string_pretty(result)
        .map_err(|e| format!("failed to serialize run result: {e}"))?;
    crate::filelock::write_locked(&path, &data).map_err(|e| format!("failed to write run log: {e}"))
}

fn load_run_logs(job_id: &str, limit: usize) -> Result<Vec<CronRunResult>, String> {
    let dir = job_logs_dir(job_id);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<_> = fs::read_dir(&dir)
        .map_err(|e| format!("failed to read logs dir: {e}"))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext == "json")
                .unwrap_or(false)
        })
        .collect();

    // Sort by filename descending (newest first)
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    entries.truncate(limit);

    let mut results = Vec::new();
    for entry in entries {
        let data = crate::filelock::read_locked(&entry.path())
            .map_err(|e| format!("failed to read log entry: {e}"))?;
        if let Some(data) = data {
            if let Ok(r) = serde_json::from_str::<CronRunResult>(&data) {
                results.push(r);
            }
        }
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// Tail helper — keep last N bytes of output
// ---------------------------------------------------------------------------

const TAIL_BYTES: usize = 2048;

fn tail_string(s: &str) -> String {
    if s.len() <= TAIL_BYTES {
        s.to_string()
    } else {
        let start = s.len() - TAIL_BYTES;
        // Find the next char boundary to avoid splitting a multi-byte char
        let start = s.ceil_char_boundary(start);
        format!("...{}", &s[start..])
    }
}

// ---------------------------------------------------------------------------
// Job execution
// ---------------------------------------------------------------------------

fn execute_prompt_job(
    job: &CronJob,
    prompt: &str,
    start: &chrono::DateTime<chrono::Utc>,
    started_at: &str,
) -> CronRunResult {
    let owner_uid = match job.owner_uid {
        Some(uid) if uid != 0 => uid,
        _ => return failed_run(started_at, start, "automation has no non-root owner"),
    };
    let owner_home = match validated_owner_home(owner_uid, job.owner_home.as_deref()) {
        Ok(home) => home,
        Err(error) => return failed_run(started_at, start, &error),
    };
    let caps = crate::yuosd::system_caps::system_agent_caps(owner_uid, &owner_home);
    let tier = job
        .tier
        .unwrap_or(Role::AgentHost.credential_tier())
        .max(Role::AgentHost.credential_tier());
    let client = crate::session::SessionClient::new(
        crate::session::SessionSource::ScheduledTrigger,
        false,
        true,
    );
    let store = match crate::agent::service::Store::open_default() {
        Ok(store) => store,
        Err(error) => return failed_run(started_at, start, &format!("open agent job store: {error}")),
    };
    let session = match job
        .session_id
        .as_deref()
        .and_then(|id| reusable_session(id, owner_uid))
    {
        Some(session) => session,
        None => {
            let session = match create_automation_session(job, owner_uid, tier, client, &caps) {
                Ok(session) => session,
                Err(error) => return failed_run(started_at, start, &error),
            };
            let id = session.as_str().to_string();
            if let Err(error) = update_job(&job.id, |mut current| {
                current.session_id = Some(id);
                Ok(current)
            }) {
                tracing::warn!(job_id = %job.id, %error, "cron: could not record the automation session");
            }
            session
        }
    };
    if job.overlap_policy == OverlapPolicy::Skip {
        match previous_run_active(&store, session.as_str(), prompt) {
            Ok(false) => {}
            Ok(true) => {
                return prompt_run(
                    started_at,
                    start,
                    "skipped",
                    format!("Previous run is still active (session {})", session.as_str()),
                )
            }
            Err(error) => {
                return failed_run(started_at, start, &format!("read agent job store: {error}"))
            }
        }
    }
    let pending = crate::agent::service::Job::new_pending_with_client(
        prompt.to_string(),
        None,
        None,
        Some(session.as_str().to_string()),
        None,
        Some(owner_uid),
        Some(owner_home.to_string_lossy().into_owned()),
        client,
    );
    let submitted = match store.publish(pending) {
        Ok(submitted) => submitted,
        Err(error) => return failed_run(started_at, start, &format!("enqueue agent task: {error}")),
    };
    prompt_run(
        started_at,
        start,
        "success",
        format!("Queued agent task {} (session {})", submitted.id, session.as_str()),
    )
}

fn prompt_run(
    started_at: &str,
    start: &chrono::DateTime<chrono::Utc>,
    status: &str,
    output: String,
) -> CronRunResult {
    let end = chrono::Utc::now();
    CronRunResult {
        started_at: started_at.to_string(),
        finished_at: Some(format_time(&end)),
        exit_code: Some(0),
        status: status.to_string(),
        stdout_tail: Some(output),
        stderr_tail: None,
        duration_ms: Some(end.signed_duration_since(*start).num_milliseconds().max(0) as u64),
        run_id: None,
        pid: None,
        pid_start_time_ticks: None,
    }
}

/// The job's conversation when it still belongs to the owner: a visible
/// conversation, or the session a previous run created for the job.
fn reusable_session(id: &str, owner_uid: u32) -> Option<crate::session::SessionId> {
    let session = id.parse::<crate::session::SessionId>().ok()?;
    if crate::yuosd::conversations::is_live_conversation(&session, owner_uid) {
        return Some(session);
    }
    let meta = crate::session::get_meta(&session).ok()?;
    (meta.owner_uid == Some(owner_uid) && meta.creator_runtime.as_deref() == Some("cron"))
        .then_some(session)
}

fn create_automation_session(
    job: &CronJob,
    owner_uid: u32,
    tier: u8,
    client: crate::session::SessionClient,
    caps: &CapSet,
) -> Result<crate::session::SessionId, String> {
    let session = crate::session::create(format!("Automation: {}", job.display_title()))
        .map_err(|error| format!("create session: {error}"))?;
    let configured = crate::session::update_meta(&session, |meta| {
        meta.creator_runtime = Some("cron".to_string());
        meta.role = Some(Role::AgentHost);
        meta.credential_tier = Some(tier);
        meta.owner_uid = Some(owner_uid);
        meta.client = client;
        meta.origin = Some(crate::session::SessionOrigin::TriggerDelegation);
    })
    .map_err(|error| format!("configure session: {error}"))
    .and_then(|()| {
        crate::session::set_caps(&session, caps).map_err(|error| format!("set session caps: {error}"))
    });
    if let Err(error) = configured {
        let _ = crate::session::end(&session, crate::session::Status::Failed);
        return Err(error);
    }
    Ok(session)
}

/// Whether an earlier run of this prompt is still queued or working in the
/// session, so a fast schedule does not stack runs behind a slow one.
fn previous_run_active(
    store: &crate::agent::service::Store,
    session: &str,
    prompt: &str,
) -> std::io::Result<bool> {
    use crate::agent::service::JobStatus;
    for status in [JobStatus::Pending, JobStatus::Running, JobStatus::WaitingApproval] {
        if store.list_bucket(status, None)?.iter().any(|active| {
            active.session_id.as_deref() == Some(session)
                && active.client.source == crate::session::SessionSource::ScheduledTrigger
                && active.prompt == prompt
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn execute_notify_job(
    job: &CronJob,
    message: &str,
    run_id: &str,
    start: &chrono::DateTime<chrono::Utc>,
    started_at: &str,
) -> CronRunResult {
    let owner_uid = match job.owner_uid {
        Some(uid) if uid != 0 => uid,
        _ => return failed_run(started_at, start, "reminder has no non-root owner"),
    };
    let mut draft = crate::notifications::NotificationDraft::new(
        "cron",
        "cron.reminder",
        crate::notifications::Severity::Info,
        job.display_title(),
        message,
    )
    .dedupe(format!("cron:{}:{run_id}:reminder", job.id));
    draft.job_id = Some(job.id.clone());
    draft.presentation = Some(crate::notifications::NotificationPresentation {
        app_name: "Yu OS Reminders".to_string(),
        icon: "com.yuos.Agent".to_string(),
        expire_ms: 15_000,
        transient: false,
        copy: None,
    });
    if let Err(error) = crate::yuosd::notifications::publish_for_owner(owner_uid, draft) {
        return failed_run(started_at, start, &format!("publish reminder notification: {error}"));
    }
    let end = chrono::Utc::now();
    let duration = (end - *start).num_milliseconds().max(0) as u64;
    CronRunResult {
        started_at: started_at.to_string(),
        finished_at: Some(format_time(&end)),
        exit_code: Some(0),
        status: "success".to_string(),
        stdout_tail: None,
        stderr_tail: None,
        duration_ms: Some(duration),
        run_id: None,
        pid: None,
        pid_start_time_ticks: None,
    }
}

fn execute_job(job: &CronJob, run_id: &str) -> CronRunResult {
    let start = chrono::Utc::now();
    let started_at = format_time(&start);

    if let Some(message) = job.notify.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        return execute_notify_job(job, message, run_id, &start, &started_at);
    }

    if let Some(prompt) = job.prompt.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        return execute_prompt_job(job, prompt, &start, &started_at);
    }

    // Build the subprocess command
    #[cfg(unix)]
    let (shell, shell_flag) = ("sh", "-c");
    #[cfg(not(unix))]
    let (shell, shell_flag) = ("cmd", "/c");

    let owner_uid = match job.owner_uid {
        Some(uid) if uid != 0 => uid,
        _ => return failed_run(&started_at, &start, "cron job has no non-root owner"),
    };
    let owner_home = match validated_owner_home(owner_uid, job.owner_home.as_deref()) {
        Ok(home) => home,
        Err(error) => return failed_run(&started_at, &start, &error),
    };
    let caps = match job.caps.clone() {
        Some(caps) => {
            let safe_caps = Role::AgentHost.caps_with_scopes(
                Some(Scope::path(format!("{}/**", owner_home.display()))),
                Some(Scope::Wild),
                Some(Scope::Wild),
            );
            caps.intersect(&safe_caps)
        }
        None => return failed_run(&started_at, &start, "cron job has no capability snapshot"),
    };
    if !caps.covers(&Cap::new(Verb::PROC_SPAWN, Scope::Wild)) {
        return failed_run(
            &started_at,
            &start,
            "cron job capability snapshot does not permit process execution",
        );
    }
    let tier = job
        .tier
        .unwrap_or(Role::AgentHost.credential_tier())
        .max(Role::AgentHost.credential_tier());
    let session_id = format!("cron-{}", uuid::Uuid::new_v4().simple());
    let session = crate::proc::SessionInfo {
        session_id: session_id.clone(),
        pid: 0,
        command: vec![job.command.clone()],
        started_at: started_at.clone(),
        stdout_path: String::new(),
        stderr_path: String::new(),
        group: Some("cron".to_string()),
        parent: None,
        workdir: Some(owner_home.to_string_lossy().into_owned()),
        exit_code: None,
        ended_at: None,
        tier: Some(tier),
        scope: job.scope.clone(),
        priority: None,
        caps: Some(caps.clone()),
        transient_caps: None,
        role: Some(Role::AgentHost.name().to_string()),
        app_id: None,
        pending_bind: true,
        start_time_ticks: None,
        client: crate::session::SessionClient::new(
            crate::session::SessionSource::ScheduledTrigger,
            false,
            true,
        ),
    };
    if let Err(error) = crate::proc::register_session_for_owner(session, owner_uid) {
        return failed_run(
            &started_at,
            &start,
            &format!("register cron session: {error}"),
        );
    }
    let _session_guard = CronSessionGuard {
        id: session_id.clone(),
        uid: owner_uid,
    };

    let mut cmd = std::process::Command::new(crate::bridge::app_runner_path());
    cmd.arg("--").arg(shell).arg(shell_flag).arg(&job.command);
    // Default stdin to /dev/null so a job that mistakenly tries to
    // read input doesn't block forever inheriting the yu parent
    // tty / pipe.
    cmd.stdin(std::process::Stdio::null());

    // Inject cron context env vars
    cmd.env("YUOS_CRON_JOB", &job.id);
    cmd.env("YUOS_SESSION", &session_id);
    cmd.env(
        "YUOS_PROC_DATA_DIR",
        PathBuf::from("/run/yuos/caps").join(owner_uid.to_string()),
    );
    cmd.env("HOME", &owner_home).env("YUOS_HOME", &owner_home);

    // Inject tier/scope if specified
    cmd.env("YUOS_TIER", tier.to_string());
    if let Some(ref scope) = job.scope {
        cmd.env("YUOS_SCOPE", scope);
    }

    // Keep plaintext credentials in sealed anonymous memfds. Injection
    // is enabled only when Yama blocks same-UID ptrace/proc-fd access;
    // the child is also marked non-dumpable before exec as defense in depth.
    let mut credential_files = Vec::new();
    if !job.credentials.is_empty() {
        if let Err(error) = require_proc_credential_isolation() {
            return failed_run(&started_at, &start, &error);
        }
    }
    for cred_name in &job.credentials {
        let requested = Cap::new(
            Verb::SECRET_READ,
            Scope::name(format!("default/{cred_name}")),
        );
        if !caps.covers(&requested) {
            return failed_run(
                &started_at,
                &start,
                &format!("cron job lacks secret.read for `{cred_name}`"),
            );
        }
        match crate::credential::load_for_scheduler(
            cred_name,
            "default",
            &owner_home,
            owner_uid,
            tier,
        ) {
            Ok(val) => {
                let safe_name = cred_name.to_uppercase().replace('-', "_");
                let file = match prepare_credential_memfd(cred_name, &val) {
                    Ok(file) => file,
                    Err(error) => {
                        return failed_run(
                            &started_at,
                            &start,
                            &format!("prepare credential `{cred_name}`: {error}"),
                        );
                    }
                };
                #[cfg(unix)]
                let path = {
                    use std::os::unix::io::AsRawFd;
                    format!("/proc/self/fd/{}", file.as_raw_fd())
                };
                #[cfg(not(unix))]
                let path = String::new();
                let env_key = format!("YUOS_CRED_{}_FILE", safe_name);
                cmd.env(env_key, path);
                credential_files.push(file);
            }
            Err(e) => {
                return failed_run(
                    &started_at,
                    &start,
                    &format!("load credential `{cred_name}`: {e}"),
                );
            }
        }
    }

    // Capture output
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    let credential_fds: Vec<_> = {
        use std::os::unix::io::AsRawFd;
        credential_files
            .iter()
            .map(|file| file.as_raw_fd())
            .collect()
    };
    #[cfg(not(unix))]
    let credential_fds = Vec::new();
    if let Err(error) = apply_cron_identity(&mut cmd, owner_uid, &owner_home, &credential_fds) {
        return failed_run(&started_at, &start, &error);
    }

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let end = chrono::Utc::now();
            let duration = (end - start).num_milliseconds().max(0) as u64;
            return CronRunResult {
                started_at,
                finished_at: Some(format_time(&end)),
                exit_code: None,
                status: "failed".to_string(),
                stdout_tail: None,
                stderr_tail: Some(format!("failed to spawn: {e}")),
                duration_ms: Some(duration),
                run_id: None,
                pid: None,
                pid_start_time_ticks: None,
            };
        }
    };
    drop(credential_files);
    let child_pid = child.id();
    if let Err(error) =
        crate::proc::bind_session_process_for_owner(&session_id, child_pid, owner_uid)
    {
        let mut child = child;
        let _ = terminate_previous_run(
            child_pid,
            crate::proc::read_start_time_ticks_pub(child_pid),
            Some(owner_uid),
        );
        let _ = child.wait();
        return failed_run(&started_at, &start, &error);
    }
    let child_start_time = crate::proc::read_start_time_ticks_pub(child_pid);
    if let Err(error) = update_job(&job.id, |mut current| {
        let Some(marker) = current.last_run.as_mut() else {
            return Err("cron run marker disappeared before process bind".to_string());
        };
        if marker.status != "running" || marker.run_id.as_deref() != Some(run_id) {
            return Err("cron run lease changed before process bind".to_string());
        }
        marker.pid = Some(child_pid);
        marker.pid_start_time_ticks = child_start_time;
        Ok(current)
    }) {
        let mut child = child;
        let _ = terminate_previous_run(child_pid, child_start_time, Some(owner_uid));
        let _ = child.wait();
        return failed_run(
            &started_at,
            &start,
            &format!("persist cron process identity: {error}"),
        );
    }

    // Always go through the bounded drainer. The previous
    // wait_with_output path read ALL output into memory, so a
    // multi-GB log line would OOM the cron driver and take down
    // tick processing for every other job.
    let effective_timeout = job
        .timeout_secs
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .clamp(1, MAX_TIMEOUT_SECS);
    let mut result = wait_with_timeout_for_owner(
        child,
        &started_at,
        &start,
        effective_timeout,
        owner_uid,
        child_start_time,
    );
    result.run_id = Some(run_id.to_string());
    result.pid = Some(child_pid);
    result.pid_start_time_ticks = child_start_time;
    result
}

#[cfg(target_os = "linux")]
fn prepare_credential_memfd(name: &str, value: &str) -> std::io::Result<std::fs::File> {
    use std::io::Write;
    use std::os::unix::io::FromRawFd;

    let label = std::ffi::CString::new(format!("yuos-cron-{name}"))
        .map_err(|_| std::io::Error::other("credential name contains NUL"))?;
    let fd =
        unsafe { libc::memfd_create(label.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(value.as_bytes())?;
    file.flush()?;
    if unsafe { libc::lseek(fd, 0, libc::SEEK_SET) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn require_proc_credential_isolation() -> Result<(), String> {
    let value = fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
        .map_err(|error| format!("read kernel.yama.ptrace_scope: {error}"))?;
    let level = value
        .trim()
        .parse::<u32>()
        .map_err(|error| format!("parse kernel.yama.ptrace_scope: {error}"))?;
    if level < 2 {
        return Err("cron credentials require kernel.yama.ptrace_scope=2 or stronger".to_string());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn require_proc_credential_isolation() -> Result<(), String> {
    Err("cron credential isolation requires Linux".to_string())
}

#[cfg(not(target_os = "linux"))]
fn prepare_credential_memfd(_name: &str, _value: &str) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::other(
        "cron credential injection requires Linux memfd",
    ))
}

fn reject_symlink(path: &std::path::Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(std::io::Error::other(format!(
            "refusing symlink credential path {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn cleanup_runtime_credentials() -> Result<(), String> {
    let root = PathBuf::from("/run/yuos/cron");
    reject_symlink(&root).map_err(|error| format!("inspect cron runtime: {error}"))?;
    match fs::remove_dir_all(&root) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("remove stale cron credentials: {error}")),
    }
}

fn wait_with_timeout(
    child: std::process::Child,
    started_at: &str,
    start: &chrono::DateTime<chrono::Utc>,
    timeout_secs: u64,
) -> CronRunResult {
    wait_with_timeout_inner(child, started_at, start, timeout_secs, None)
}

fn wait_with_timeout_for_owner(
    child: std::process::Child,
    started_at: &str,
    start: &chrono::DateTime<chrono::Utc>,
    timeout_secs: u64,
    owner_uid: u32,
    child_start_time: Option<u64>,
) -> CronRunResult {
    wait_with_timeout_inner(
        child,
        started_at,
        start,
        timeout_secs,
        Some((owner_uid, child_start_time)),
    )
}

fn wait_with_timeout_inner(
    mut child: std::process::Child,
    started_at: &str,
    start: &chrono::DateTime<chrono::Utc>,
    timeout_secs: u64,
    run_identity: Option<(u32, Option<u64>)>,
) -> CronRunResult {
    use std::sync::{Arc, Mutex};
    use std::thread;

    /// Per-stream output cap. A misbehaving job can otherwise pin
    /// gigabytes in the cron driver's RSS and OOM-kill the
    /// scheduler. We cap at 1 MiB which is far larger than the
    /// 2 KiB tail we eventually keep — plenty of headroom for the
    /// `tail_string` window — and continue draining the pipe past
    /// the cap so the writer doesn't wedge on a full pipe.
    const STREAM_CAP_BYTES: usize = 1024 * 1024;

    let deadline = if timeout_secs == u64::MAX {
        None
    } else {
        Some(std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs))
    };

    // Drain stdout / stderr on background threads while we poll
    // try_wait. Without this, a job that produces more than the
    // kernel pipe buffer (~64 KiB on Linux) blocks on write to a
    // full pipe and never exits, our try_wait perpetually returns
    // None, and we falsely report "timeout" even though the command
    // would have completed if anyone had been reading its output.
    //
    // Threads exit when read sees EOF, which happens when either
    // the child exits naturally OR we kill it on timeout. They keep
    // draining past STREAM_CAP_BYTES but discard those bytes so the
    // pipe never fills and the child never blocks.
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stdout_truncated = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stderr_truncated = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let drain_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stdout_thread = stdout.map(|mut s| {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            if let Err(error) = set_nonblocking_fd(s.as_raw_fd()) {
                tracing::warn!(error = %error, "failed to make cron stdout nonblocking");
            }
        }
        let buf = Arc::clone(&stdout_buf);
        let truncated = Arc::clone(&stdout_truncated);
        let stop = Arc::clone(&drain_stop);
        thread::spawn(move || drain_capped(&mut s, &buf, &truncated, &stop, STREAM_CAP_BYTES))
    });
    let stderr_thread = stderr.map(|mut s| {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            if let Err(error) = set_nonblocking_fd(s.as_raw_fd()) {
                tracing::warn!(error = %error, "failed to make cron stderr nonblocking");
            }
        }
        let buf = Arc::clone(&stderr_buf);
        let truncated = Arc::clone(&stderr_truncated);
        let stop = Arc::clone(&drain_stop);
        thread::spawn(move || drain_capped(&mut s, &buf, &truncated, &stop, STREAM_CAP_BYTES))
    });

    // Poll for natural exit; break on exit or on timeout-induced kill.
    enum Reap {
        Exited(std::process::ExitStatus, bool),
        Killed,
        Errored(String),
    }
    let reap = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let terminated_descendants = run_identity
                    .map(|(owner_uid, _)| {
                        process_group_alive(child.id())
                            && terminate_known_process_group(child.id(), owner_uid)
                    })
                    .unwrap_or(false);
                break Reap::Exited(status, terminated_descendants);
            }
            Ok(None) => {
                if let Some(dl) = deadline {
                    if std::time::Instant::now() >= dl {
                        match run_identity {
                            Some((owner_uid, child_start_time)) => {
                                let _ = terminate_previous_run(
                                    child.id(),
                                    child_start_time,
                                    Some(owner_uid),
                                );
                            }
                            None => {
                                let _ = child.kill();
                            }
                        }
                        let _ = child.wait(); // reap
                        break Reap::Killed;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => break Reap::Errored(format!("wait error: {e}")),
        }
    };

    drain_stop.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(t) = stdout_thread {
        let _ = t.join();
    }
    if let Some(t) = stderr_thread {
        let _ = t.join();
    }
    let stdout_string =
        String::from_utf8_lossy(&stdout_buf.lock().expect("stdout buf")).into_owned();
    let stderr_string =
        String::from_utf8_lossy(&stderr_buf.lock().expect("stderr buf")).into_owned();
    let stdout_tail = if stdout_string.is_empty() {
        None
    } else {
        Some(tail_string(&stdout_string))
    };
    let stderr_tail_base = if stderr_string.is_empty() {
        None
    } else {
        Some(tail_string(&stderr_string))
    };
    let stdout_tail = if stdout_truncated.load(std::sync::atomic::Ordering::Relaxed) {
        Some(format!(
            "{}\n[truncated: stdout exceeded {} bytes]",
            stdout_tail.as_deref().unwrap_or(""),
            STREAM_CAP_BYTES
        ))
    } else {
        stdout_tail
    };
    let stderr_tail_base = if stderr_truncated.load(std::sync::atomic::Ordering::Relaxed) {
        Some(format!(
            "{}\n[truncated: stderr exceeded {} bytes]",
            stderr_tail_base.as_deref().unwrap_or(""),
            STREAM_CAP_BYTES
        ))
    } else {
        stderr_tail_base
    };

    let end = chrono::Utc::now();
    let duration = (end - *start).num_milliseconds().max(0) as u64;

    match reap {
        Reap::Exited(status, terminated_descendants) => {
            let code = status.code();
            let s = if status.success() && !terminated_descendants {
                "success"
            } else {
                "failed"
            };
            let stderr_tail = if terminated_descendants {
                Some(
                    stderr_tail_base
                        .map(|value| {
                            format!("{value}\n[terminated: background descendants outlived shell]")
                        })
                        .unwrap_or_else(|| {
                            "[terminated: background descendants outlived shell]".to_string()
                        }),
                )
            } else {
                stderr_tail_base
            };
            CronRunResult {
                started_at: started_at.to_string(),
                finished_at: Some(format_time(&end)),
                exit_code: code,
                status: s.to_string(),
                stdout_tail,
                stderr_tail,
                duration_ms: Some(duration),
                run_id: None,
                pid: None,
                pid_start_time_ticks: None,
            }
        }
        Reap::Killed => CronRunResult {
            started_at: started_at.to_string(),
            finished_at: Some(format_time(&end)),
            exit_code: None,
            status: "timeout".to_string(),
            stdout_tail,
            stderr_tail: Some(
                stderr_tail_base
                    .map(|s| format!("{s}\n[killed: timeout after {timeout_secs}s]"))
                    .unwrap_or_else(|| format!("[killed: timeout after {timeout_secs}s]")),
            ),
            duration_ms: Some(duration),
            run_id: None,
            pid: None,
            pid_start_time_ticks: None,
        },
        Reap::Errored(msg) => CronRunResult {
            started_at: started_at.to_string(),
            finished_at: Some(format_time(&end)),
            exit_code: None,
            status: "failed".to_string(),
            stdout_tail,
            stderr_tail: Some(msg),
            duration_ms: Some(duration),
            run_id: None,
            pid: None,
            pid_start_time_ticks: None,
        },
    }
}

/// Read from `s` indefinitely until EOF, but only retain the first
/// `cap` bytes in `buf`. Bytes after `cap` are read and discarded so
/// the writer never wedges on a full pipe.
fn drain_capped<R: std::io::Read>(
    s: &mut R,
    buf: &std::sync::Mutex<Vec<u8>>,
    truncated: &std::sync::atomic::AtomicBool,
    stop: &std::sync::atomic::AtomicBool,
    cap: usize,
) {
    let mut chunk = [0u8; 8192];
    loop {
        match s.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                let mut held = buf.lock().expect("drain buf");
                if held.len() < cap {
                    let want = (cap - held.len()).min(n);
                    held.extend_from_slice(&chunk[..want]);
                    if n > want {
                        truncated.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    truncated.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}

#[cfg(unix)]
fn set_nonblocking_fd(fd: std::os::unix::io::RawFd) -> std::io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Overlap checking
// ---------------------------------------------------------------------------

/// Whether the job's last-recorded run is still active.
///
/// Returns true only when the recorded pid is still alive. Crashes
/// of the yu process while a run was marked `running` would
/// otherwise leave `last_run.status == "running"` on disk forever
/// — blocking every subsequent tick under the default Skip policy.
fn is_running(job: &CronJob) -> bool {
    let Some(r) = &job.last_run else {
        return false;
    };
    if r.status != "running" {
        return false;
    }
    match r.pid {
        Some(pid) => {
            crate::proc::is_alive_with_start_time(pid, r.pid_start_time_ticks)
                || job
                    .owner_uid
                    .is_some_and(|uid| process_group_alive(pid) && process_group_owned_by(pid, uid))
        }
        None => chrono::DateTime::parse_from_rfc3339(&r.started_at)
            .ok()
            .map(|started| chrono::Utc::now().signed_duration_since(started))
            .is_some_and(|age| {
                age >= chrono::Duration::zero() && age <= chrono::Duration::seconds(30)
            }),
    }
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        if std::path::Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as i32, 0) };
        if rc == 0 {
            return true;
        }
        let err = std::io::Error::last_os_error();
        err.raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn terminate_previous_run(
    pid: u32,
    start_time_ticks: Option<u64>,
    owner_uid: Option<u32>,
) -> Result<(), String> {
    #[cfg(unix)]
    {
        let expected_start =
            start_time_ticks.ok_or_else(|| "previous run has no process start time".to_string())?;
        let owner_uid = owner_uid.ok_or_else(|| "previous run has no trusted owner".to_string())?;
        let leader_alive = crate::proc::is_alive_with_start_time(pid, Some(expected_start));
        if !leader_alive && !process_group_alive(pid) {
            return Ok(());
        }
        if leader_alive && process_uid(pid) != Some(owner_uid) {
            return Err(format!(
                "previous run pid {pid} is not owned by uid {owner_uid}"
            ));
        }
        if !process_group_owned_by(pid, owner_uid) {
            return Err(format!(
                "previous run process group {pid} contains foreign processes"
            ));
        }
        if unsafe { libc::kill(-(pid as i32), libc::SIGTERM) } != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!("signal previous run {pid}: {error}"));
            }
            return Ok(());
        }
        for _ in 0..20 {
            if !process_group_alive(pid) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if !process_group_alive(pid) {
            return Ok(());
        }
        if unsafe { libc::kill(-(pid as i32), libc::SIGKILL) } != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!("kill previous run {pid}: {error}"));
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, start_time_ticks, owner_uid);
        Err("overlap_policy=Kill requires Unix".to_string())
    }
}

#[cfg(unix)]
fn process_group_alive(group_leader: u32) -> bool {
    let code = unsafe { libc::kill(-(group_leader as i32), 0) };
    if code == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(unix)]
fn terminate_known_process_group(group_leader: u32, owner_uid: u32) -> bool {
    if !process_group_alive(group_leader) {
        return false;
    }
    if !process_group_owned_by(group_leader, owner_uid) {
        tracing::error!(
            group_leader,
            owner_uid,
            "refusing to terminate cron process group with foreign members"
        );
        return false;
    }
    let _ = unsafe { libc::kill(-(group_leader as i32), libc::SIGTERM) };
    for _ in 0..20 {
        if !process_group_alive(group_leader) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if process_group_alive(group_leader) {
        let _ = unsafe { libc::kill(-(group_leader as i32), libc::SIGKILL) };
    }
    true
}

#[cfg(not(unix))]
fn terminate_known_process_group(_group_leader: u32, _owner_uid: u32) -> bool {
    false
}

#[cfg(not(unix))]
fn process_group_alive(_group_leader: u32) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn process_uid(pid: u32) -> Option<u32> {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("Uid:")
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u32>().ok())
            })
        })
}

#[cfg(target_os = "linux")]
fn process_group_owned_by(group_leader: u32, owner_uid: u32) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    let mut found = false;
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(close) = stat.rfind(')') else {
            continue;
        };
        let Some(pgrp) = stat[close + 1..]
            .split_whitespace()
            .nth(2)
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        if pgrp != group_leader {
            continue;
        }
        found = true;
        if process_uid(pid) != Some(owner_uid) {
            return false;
        }
    }
    found
}

#[cfg(not(target_os = "linux"))]
fn process_group_owned_by(_group_leader: u32, _owner_uid: u32) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
fn process_uid(_pid: u32) -> Option<u32> {
    None
}

// ---------------------------------------------------------------------------
// Validate job ID
// ---------------------------------------------------------------------------

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("job ID cannot be empty".into());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("job ID must be alphanumeric (hyphens/underscores allowed)".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Route a cron subcommand.
pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    // Inside the group-stripped yuos-agentd worker, route cron commands
    // through the owner host process so `yu cron` connects to `yuosd`
    // (`scheduler.run`) and shares the exact same `/var/lib/yuos/cron` store
    // as the Automations UI and kernel heartbeat.
    if command != "tick" && crate::sandbox::has_host_exec_hook() {
        let mut argv = Vec::with_capacity(args.len() + 3);
        argv.push(
            std::env::var("YUOS_BIN")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "/usr/local/bin/yu".to_string()),
        );
        argv.push("cron".to_string());
        argv.push(command.to_string());
        argv.extend(args.iter().cloned());
        // Bind a new job to the conversation this task belongs to; `yuosd`
        // keeps it only when it is one of the owner's conversations.
        if command == "add" && !args.iter().any(|arg| arg == "--conversation") {
            if let Some(session) = crate::proc::current_session_id() {
                argv.push("--conversation".to_string());
                argv.push(session);
            }
        }
        // The owner may first have to approve the saved credentials of a job.
        let timeout = crate::router::SCHEDULER_APPROVAL_WAIT.as_secs() + 30;
        let value = crate::sandbox::exec_via_host_hook(&argv, "/", timeout, false)?;
        let stdout = value.get("stdout").and_then(Value::as_str).unwrap_or("");
        let stderr = value.get("stderr").and_then(Value::as_str).unwrap_or("");
        let exit_code = value.get("exit_code").and_then(Value::as_i64).unwrap_or(-1);
        if exit_code != 0 {
            let msg = if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else if !stdout.trim().is_empty() {
                stdout.trim().to_string()
            } else {
                format!("yu cron {command} failed with exit code {exit_code}")
            };
            return Err(msg);
        }
        return serde_json::from_str::<Value>(stdout.trim())
            .map_err(|e| format!("parse yu cron output: {e} ({stdout})"));
    }

    match command {
        "add" => cmd_add(args),
        "remove" => cmd_remove(args),
        "list" => cmd_list(args),
        "status" => cmd_status(args),
        "enable" => cmd_enable(args),
        "disable" => cmd_disable(args),
        "logs" => cmd_logs(args),
        "run" => cmd_run(args),
        "tick" => cmd_tick(args),
        _ => Err(format!("unknown cron command: {command}")),
    }
}

/// Register a new cron job / automation.
///
/// Usage: yu cron add <id> --schedule "0 9 * * *" (--prompt "..." | --command "...") [options]
fn cmd_add(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args.first().ok_or(
        "usage: yu cron add <id> --schedule \"EXPR\" (--prompt \"PROMPT\" | --command \"CMD\") \
         [--title TEXT] [--description TEXT] [--once] [--until YYYY-MM-DD|RFC3339] \
         [--conversation SESSION] [--tier N] [--scope PATH] \
         [--credentials k1,k2] [--overlap skip|queue|kill|allow] [--timeout SECS]",
    )?;
    validate_id(id)?;

    let mut schedule: Option<String> = None;
    let mut command: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut notify: Option<String> = None;
    let mut title = String::new();
    let mut description = String::new();
    let mut one_shot = false;
    let mut tier: Option<u8> = None;
    let mut scope: Option<String> = None;
    let mut credentials: Vec<String> = Vec::new();
    let mut overlap_policy = OverlapPolicy::Skip;
    let mut timeout_secs: Option<u64> = None;
    let mut conversation: Option<String> = None;
    let mut until: Option<chrono::DateTime<chrono::Utc>> = None;

    let mut i = 1; // skip the id arg
    while i < args.len() {
        match args[i].as_str() {
            "--schedule" if i + 1 < args.len() => {
                schedule = Some(args[i + 1].clone());
                i += 2;
            }
            "--command" if i + 1 < args.len() => {
                command = Some(args[i + 1].clone());
                i += 2;
            }
            "--prompt" if i + 1 < args.len() => {
                let p = args[i + 1].trim().to_string();
                if !p.is_empty() {
                    prompt = Some(p);
                }
                i += 2;
            }
            "--notify" if i + 1 < args.len() => {
                let m = args[i + 1].trim().to_string();
                if !m.is_empty() {
                    notify = Some(m);
                }
                i += 2;
            }
            "--title" if i + 1 < args.len() => {
                title = args[i + 1].trim().to_string();
                i += 2;
            }
            "--description" if i + 1 < args.len() => {
                description = args[i + 1].clone();
                i += 2;
            }
            "--once" => {
                one_shot = true;
                i += 1;
            }
            "--until" if i + 1 < args.len() => {
                until = Some(parse_until(&args[i + 1])?);
                i += 2;
            }
            "--conversation" if i + 1 < args.len() => {
                conversation = Some(args[i + 1].clone());
                i += 2;
            }
            "--tier" if i + 1 < args.len() => {
                let t = args[i + 1]
                    .parse::<u8>()
                    .map_err(|_| "tier must be 0-3".to_string())?;
                if t > 3 {
                    return Err("tier must be 0-3".into());
                }
                tier = Some(t);
                i += 2;
            }
            "--scope" if i + 1 < args.len() => {
                scope = Some(args[i + 1].clone());
                i += 2;
            }
            "--credentials" if i + 1 < args.len() => {
                credentials = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                i += 2;
            }
            "--overlap" if i + 1 < args.len() => {
                overlap_policy = match args[i + 1].as_str() {
                    "skip" | "Skip" => OverlapPolicy::Skip,
                    "queue" | "Queue" => OverlapPolicy::Queue,
                    "kill" | "Kill" => OverlapPolicy::Kill,
                    "allow" | "Allow" => OverlapPolicy::Allow,
                    other => {
                        return Err(format!(
                            "unknown overlap policy: {other}. valid: skip, queue, kill, allow"
                        ))
                    }
                };
                i += 2;
            }
            "--timeout" if i + 1 < args.len() => {
                let timeout = args[i + 1]
                    .parse::<u64>()
                    .map_err(|_| "timeout must be a positive integer (seconds)".to_string())?;
                if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
                    return Err(format!(
                        "timeout must be between 1 and {MAX_TIMEOUT_SECS} seconds"
                    ));
                }
                timeout_secs = Some(timeout);
                i += 2;
            }
            _ => {
                i += 1;
            }
        }
    }

    let schedule = schedule.ok_or("--schedule is required")?;
    if notify.is_none()
        && prompt.is_none()
        && command.as_deref().map(str::trim).unwrap_or("").is_empty()
    {
        return Err("one of --notify, --prompt, or --command is required".to_string());
    }
    let command = command.unwrap_or_default();

    // Validate the schedule parses correctly
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(format!(
            "invalid cron schedule: expected 5 fields (minute hour day month weekday), got {}",
            fields.len()
        ));
    }

    let now = chrono::Utc::now();
    if until.is_some_and(|until| until <= now) {
        return Err("--until is already in the past".to_string());
    }
    let owner = current_owner()?;
    // Prompt runs continue in the conversation that asked for the job.
    let session_id = conversation
        .filter(|_| prompt.is_some())
        .and_then(|id| id.parse::<crate::session::SessionId>().ok())
        .filter(|id| crate::yuosd::conversations::is_live_conversation(id, owner.uid))
        .map(|id| id.as_str().to_string());
    if notify.is_some() {
        if !owner.caps.covers(&Cap::new(Verb::UI_NOTIFY, Scope::Wild)) {
            return Err("reminder owner lacks ui.notify:* for notifications".to_string());
        }
    } else if prompt.is_some() {
        if !owner.caps.covers(&Cap::new(Verb::AGENT_SPAWN, Scope::Wild)) {
            return Err("automation owner lacks agent.spawn:* for agent execution".to_string());
        }
    } else if !owner.caps.covers(&Cap::new(Verb::PROC_SPAWN, Scope::Wild)) {
        return Err("cron owner lacks proc.spawn:* for shell execution".to_string());
    }
    let tier = match (tier, owner.tier) {
        (Some(requested), Some(parent)) if requested < parent => {
            return Err(format!(
                "cron tier {requested} would exceed owner tier {parent}"
            ));
        }
        (Some(requested), Some(_)) => Some(requested),
        (Some(_), None) => {
            return Err("cron owner session has no credential tier".to_string());
        }
        (None, parent) => parent,
    };
    if !credentials.is_empty() && tier.is_none() {
        return Err("cron credentials require a trusted owner tier".to_string());
    }

    let mut job = CronJob {
        id: id.clone(),
        title,
        schedule: schedule.clone(),
        command,
        prompt,
        notify,
        description,
        one_shot,
        tier,
        scope,
        credentials,
        enabled: true,
        overlap_policy,
        timeout_secs,
        created_at: format_time(&now),
        last_run: None,
        next_run: None,
        owner_uid: Some(owner.uid),
        owner_home: Some(owner.home),
        caps: Some(owner.caps),
        role: owner.role,
        session_id,
        until: until.map(|until| format_time(&until)),
    };
    job.next_run = job.next_run();

    create_job(&job)?;

    Ok(json!({
        "added": job.id,
        "title": job.display_title(),
        "schedule": job.schedule,
        "one_shot": job.one_shot,
        "next_run": job.next_run,
        "until": job.until,
        "conversation": job.session_id,
    }))
}

/// Remove a cron job by ID.
fn cmd_remove(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args.first().ok_or("usage: yu cron remove <id>")?;
    let owner_uid = current_owner()?.uid;
    let job = load_job(id)?;
    require_job_owner(&job, owner_uid)?;
    let path = job_path(&job.id);

    fs::remove_file(&path).map_err(|e| format!("failed to remove job: {e}"))?;

    // Optionally clean up logs
    let logs = job_logs_dir(&job.id);
    if logs.is_dir() {
        let _ = fs::remove_dir_all(&logs);
    }

    Ok(json!({ "removed": id }))
}

/// List all cron jobs with summary status.
fn cmd_list(_args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let owner_uid = current_owner()?.uid;
    let all_jobs = list_all_jobs()?;
    let legacy_unowned = all_jobs
        .iter()
        .filter(|job| job.owner_uid.is_none())
        .count();
    let jobs: Vec<_> = all_jobs
        .into_iter()
        .filter(|job| job.owner_uid == Some(owner_uid))
        .collect();
    let job_list: Vec<Value> = jobs
        .iter()
        .map(|j| {
            let next_run = if j.enabled {
                j.next_run()
            } else {
                None
            };
            let upcoming = if j.enabled {
                upcoming_runs_local(&j.schedule, j.one_shot, j.until_time(), 7, 28)
            } else {
                Vec::new()
            };
            let mut entry = json!({
                "id": j.id,
                "title": j.display_title(),
                "description": j.description,
                "schedule": j.schedule,
                "prompt": j.prompt,
                "notify": j.notify,
                "command": j.command,
                "one_shot": j.one_shot,
                "enabled": j.enabled,
                "created_at": j.created_at,
                "next_run": next_run,
                "upcoming": upcoming,
                "until": j.until,
                "conversation": j.session_id,
            });
            if let Some(ref lr) = j.last_run {
                entry["last_run"] = json!({
                    "status": lr.status,
                    "started_at": lr.started_at,
                    "finished_at": lr.finished_at,
                    "duration_ms": lr.duration_ms,
                    "stdout_tail": lr.stdout_tail,
                    "stderr_tail": lr.stderr_tail,
                });
            }
            entry
        })
        .collect();

    let count = job_list.len();
    Ok(json!({
        "jobs": job_list,
        "count": count,
        "legacy_unowned": legacy_unowned,
        "migration": (legacy_unowned > 0).then_some(
            "legacy ownerless jobs are quarantined; recreate them to bind a trusted owner"
        ),
    }))
}

/// Detailed status of a specific job.
fn cmd_status(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args.first().ok_or("usage: yu cron status <id>")?;
    let job = load_job(id)?;
    require_job_owner(&job, current_owner()?.uid)?;

    serde_json::to_value(&job).map_err(|e| format!("failed to serialize job: {e}"))
}

/// Enable a disabled job.
fn cmd_enable(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args.first().ok_or("usage: yu cron enable <id>")?;
    let owner = current_owner()?;
    let job = update_job(id, |mut job| {
        require_job_owner(&job, owner.uid)?;
        if job.is_agent_prompt() {
            if !owner.caps.covers(&Cap::new(Verb::AGENT_SPAWN, Scope::Wild)) {
                return Err("automation owner lacks agent.spawn:* for agent execution".to_string());
            }
        } else if !owner.caps.covers(&Cap::new(Verb::PROC_SPAWN, Scope::Wild)) {
            return Err("cron owner lacks proc.spawn:* for shell execution".to_string());
        }
        match (job.tier, owner.tier) {
            (Some(job_tier), Some(owner_tier)) if job_tier < owner_tier => {
                return Err(format!(
                    "cron tier {job_tier} would exceed owner tier {owner_tier}"
                ));
            }
            (Some(_), None) => {
                return Err("cron owner session has no credential tier".to_string());
            }
            (None, Some(owner_tier)) => job.tier = Some(owner_tier),
            _ => {}
        }
        if !job.credentials.is_empty() && job.tier.is_none() {
            return Err("cron credentials require a trusted owner tier".to_string());
        }
        // A job never changes after it is created, so the owner's approval of
        // its saved credentials still holds.
        let mut caps = owner.caps;
        let approved = job.caps.iter().flat_map(|caps| caps.iter());
        caps.extend(approved.filter(|cap| cap.verb == Verb::SECRET_READ).cloned());
        job.owner_home = Some(owner.home);
        job.caps = Some(caps);
        job.role = owner.role;
        job.enabled = true;
        job.next_run = job.next_run();
        Ok(job)
    })?;

    Ok(json!({
        "id": job.id,
        "enabled": true,
    }))
}

/// Disable a job without removing it.
fn cmd_disable(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::TIME_CRON, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args.first().ok_or("usage: yu cron disable <id>")?;
    let owner_uid = current_owner()?.uid;
    let job = update_job(id, |mut job| {
        require_job_owner(&job, owner_uid)?;
        job.enabled = false;
        job.next_run = None;
        Ok(job)
    })?;

    Ok(json!({
        "id": job.id,
        "enabled": false,
    }))
}

/// View execution history for a job.
///
/// Usage: yu cron logs <id> [--limit N]
fn cmd_logs(args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::DATA_LOG_READ, Scope::wild()).map_err(|v| v.to_string())?;

    let id = args
        .first()
        .ok_or("usage: yu cron logs <id> [--limit N]")?;

    let job = load_job(id)?;
    require_job_owner(&job, current_owner()?.uid)?;

    let mut limit: usize = 20;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--limit" && i + 1 < args.len() {
            limit = args[i + 1]
                .parse::<usize>()
                .map_err(|_| "limit must be a positive integer".to_string())?;
            i += 2;
        } else {
            i += 1;
        }
    }

    let entries = load_run_logs(&job.id, limit)?;

    Ok(json!({
        "job_id": job.id,
        "entries": entries.iter().map(|r| serde_json::to_value(r).unwrap_or(json!(null))).collect::<Vec<_>>(),
        "count": entries.len(),
        "limit": limit,
    }))
}

/// Manually trigger a job immediately.
fn cmd_run(args: &[String]) -> Result<Value, String> {
    let id = args.first().ok_or("usage: yu cron run <id>")?;
    let owner = current_owner()?;
    let owner_uid = owner.uid;

    // Phase 1: claim the run slot atomically. update_job rejects
    // any concurrent claimant who saw is_running=true under Skip.
    let previous_to_kill = std::cell::RefCell::new(None);
    let job = update_job(id, |mut job| {
        require_job_owner(&job, owner_uid)?;
        if job.is_agent_prompt() {
            require_or_json(Verb::AGENT_SPAWN, Scope::wild()).map_err(|v| v.to_string())?;
        } else {
            require_or_json(Verb::PROC_SPAWN, Scope::wild()).map_err(|v| v.to_string())?;
        }
        if is_running(&job) {
            match job.overlap_policy {
                OverlapPolicy::Skip => return Err("__SKIPPED__".to_string()),
                OverlapPolicy::Queue => return Err("__QUEUED__".to_string()),
                OverlapPolicy::Kill => {
                    let Some(run) = job.last_run.as_ref() else {
                        return Err("__SKIPPED__".to_string());
                    };
                    let Some(pid) = run.pid else {
                        return Err("__PENDING__".to_string());
                    };
                    *previous_to_kill.borrow_mut() = Some((pid, run.pid_start_time_ticks));
                }
                OverlapPolicy::Allow => {}
            }
        }
        let running_marker = CronRunResult {
            started_at: format_time(&chrono::Utc::now()),
            finished_at: None,
            exit_code: None,
            status: "running".to_string(),
            stdout_tail: None,
            stderr_tail: None,
            duration_ms: None,
            run_id: Some(uuid::Uuid::new_v4().simple().to_string()),
            pid: None,
            pid_start_time_ticks: None,
        };
        job.last_run = Some(running_marker);
        Ok(job)
    });
    let job = match job {
        Ok(j) => j,
        Err(e) if e == "__SKIPPED__" => {
            publish_cron_skipped(owner_uid, id, "overlap");
            return Ok(json!({
                "job_id": id,
                "status": "skipped",
                "reason": "previous run is still running (overlap_policy: Skip)",
            }));
        }
        Err(e) if e == "__QUEUED__" => {
            publish_cron_skipped(owner_uid, id, "queued");
            return Ok(json!({
                "job_id": id,
                "status": "skipped",
                "reason": "previous run is still running (overlap_policy: Queue; retry later)",
            }));
        }
        Err(e) if e == "__PENDING__" => {
            publish_cron_skipped(owner_uid, id, "spawn-pending");
            return Ok(json!({
                "job_id": id,
                "status": "skipped",
                "reason": "previous run has not finished spawning",
            }));
        }
        Err(e) => return Err(e),
    };
    let run_id = job
        .last_run
        .as_ref()
        .and_then(|run| run.run_id.clone())
        .ok_or_else(|| "cron run claim has no run id".to_string())?;
    publish_cron_started(&job, &run_id);
    if let Some((pid, start_time)) = previous_to_kill.into_inner() {
        if let Err(error) = terminate_previous_run(pid, start_time, job.owner_uid) {
            let failure_start = chrono::Utc::now();
            let mut result = failed_run(
                &format_time(&failure_start),
                &failure_start,
                &format!("terminate previous run: {error}"),
            );
            result.run_id = Some(run_id.clone());
            let result_for_close = result.clone();
            update_job(id, |mut current| {
                if current
                    .last_run
                    .as_ref()
                    .and_then(|run| run.run_id.as_deref())
                    == Some(run_id.as_str())
                {
                    current.last_run = Some(result_for_close);
                }
                Ok(current)
            })?;
            publish_cron_result(&job, &result);
            return serde_json::to_value(&result)
                .map_err(|e| format!("failed to serialize result: {e}"));
        }
    }

    // Phase 2: execute (no lock held — the run row is the lease).
    let mut result = execute_job(&job, &run_id);
    result.run_id = Some(run_id.clone());

    // Phase 3: persist result + next_run atomically.
    let log_error = save_run_log(&job.id, &result).err();
    let result_for_close = result.clone();
    update_job(id, |mut job| {
        if job.last_run.as_ref().and_then(|run| run.run_id.as_deref()) != Some(run_id.as_str()) {
            return Ok(job);
        }
        job.last_run = Some(result_for_close);
        job.next_run = if job.enabled {
            job.next_run()
        } else {
            None
        };
        Ok(job)
    })?;
    publish_cron_result(&job, &result);

    let mut value =
        serde_json::to_value(&result).map_err(|e| format!("failed to serialize result: {e}"))?;
    value["log_error"] = json!(log_error);
    Ok(value)
}

fn ran_in_minute(job: &CronJob, tick_local: &chrono::DateTime<chrono::Local>) -> bool {
    use chrono::Datelike;
    let Some(last) = job.last_run.as_ref() else {
        return false;
    };
    let Ok(started) = chrono::DateTime::parse_from_rfc3339(&last.started_at) else {
        return false;
    };
    let local = started.with_timezone(&chrono::Local);
    local.year() == tick_local.year()
        && local.month() == tick_local.month()
        && local.day() == tick_local.day()
        && local.hour() == tick_local.hour()
        && local.minute() == tick_local.minute()
}

/// Process all due jobs. Called by an external scheduler (e.g., systemd timer)
/// every minute.
///
/// Usage: yu cron tick
fn cmd_tick(_args: &[String]) -> Result<Value, String> {
    require_or_json(Verb::SYS_KERNEL, Scope::wild()).map_err(|v| v.to_string())?;

    let now = chrono::Utc::now();
    let now_local = chrono::Local::now();
    let tick_time = now_local
        .with_nanosecond(0)
        .unwrap_or(now_local)
        .with_second(0)
        .unwrap_or(now_local);
    let jobs = list_all_jobs()?;

    let mut executed: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();

    for job in jobs {
        if !job.enabled {
            continue;
        }
        if job.ended(now) {
            if let Err(error) = update_job(&job.id, |mut current| {
                current.enabled = false;
                current.next_run = None;
                Ok(current)
            }) {
                tracing::warn!(job_id = %job.id, %error, "cron: could not stop an ended job");
            }
            continue;
        }
        if !cron_matches(&job.schedule, &tick_time) {
            continue;
        }
        if ran_in_minute(&job, &tick_time) {
            continue;
        }
        if job.owner_uid.is_none() || job.owner_home.is_none() || job.caps.is_none() {
            skipped.push(json!({
                "id": job.id,
                "reason": "legacy ownerless job is quarantined",
            }));
            continue;
        }

        // Check overlap policy
        if is_running(&job) {
            match job.overlap_policy {
                OverlapPolicy::Skip => {
                    if let Some(owner_uid) = job.owner_uid {
                        publish_cron_skipped(owner_uid, &job.id, "overlap");
                    }
                    skipped.push(json!({
                        "id": job.id,
                        "reason": "previous run still running (overlap_policy: Skip)",
                    }));
                    continue;
                }
                OverlapPolicy::Queue => {
                    // In a real implementation, we'd enqueue and wait.
                    // For simplicity, skip with a note.
                    if let Some(owner_uid) = job.owner_uid {
                        publish_cron_skipped(owner_uid, &job.id, "queued");
                    }
                    skipped.push(json!({
                        "id": job.id,
                        "reason": "previous run still running (overlap_policy: Queue, queued for next tick)",
                    }));
                    continue;
                }
                OverlapPolicy::Kill | OverlapPolicy::Allow => {
                    // Proceed with execution
                }
            }
        }

        // Phase 1: atomically claim the run slot. If another tick
        // raced us and stamped a still-live "running" marker first,
        // update_job's closure sees that and re-skips.
        let previous_to_kill = std::cell::RefCell::new(None);
        let claimed = update_job(&job.id, |mut j| {
            if !j.enabled {
                return Err("__DISABLED__".to_string());
            }
            if !cron_matches(&j.schedule, &tick_time) || ran_in_minute(&j, &tick_time) {
                return Err("__NOT_DUE__".to_string());
            }
            if is_running(&j) {
                match j.overlap_policy {
                    OverlapPolicy::Skip => return Err("__SKIPPED__".to_string()),
                    OverlapPolicy::Queue => return Err("__QUEUED__".to_string()),
                    OverlapPolicy::Kill => {
                        let Some(run) = j.last_run.as_ref() else {
                            return Err("__SKIPPED__".to_string());
                        };
                        let Some(pid) = run.pid else {
                            return Err("__PENDING__".to_string());
                        };
                        *previous_to_kill.borrow_mut() = Some((pid, run.pid_start_time_ticks));
                    }
                    OverlapPolicy::Allow => {}
                }
            }
            let running_marker = CronRunResult {
                started_at: format_time(&now),
                finished_at: None,
                exit_code: None,
                status: "running".to_string(),
                stdout_tail: None,
                stderr_tail: None,
                duration_ms: None,
                run_id: Some(uuid::Uuid::new_v4().simple().to_string()),
                pid: None,
                pid_start_time_ticks: None,
            };
            j.last_run = Some(running_marker);
            Ok(j)
        });
        let job = match claimed {
            Ok(j) => j,
            Err(e) if e == "__DISABLED__" || e == "__NOT_DUE__" => continue,
            Err(e) if e == "__SKIPPED__" => {
                if let Some(owner_uid) = job.owner_uid {
                    publish_cron_skipped(owner_uid, &job.id, "overlap");
                }
                skipped.push(json!({
                    "id": job.id,
                    "reason": "previous run still running (race with concurrent tick)",
                }));
                continue;
            }
            Err(e) if e == "__QUEUED__" => {
                if let Some(owner_uid) = job.owner_uid {
                    publish_cron_skipped(owner_uid, &job.id, "queued");
                }
                skipped.push(json!({
                    "id": job.id,
                    "reason": "previous run still running (overlap_policy: Queue)",
                }));
                continue;
            }
            Err(e) if e == "__PENDING__" => {
                if let Some(owner_uid) = job.owner_uid {
                    publish_cron_skipped(owner_uid, &job.id, "spawn-pending");
                }
                skipped.push(json!({
                    "id": job.id,
                    "reason": "previous run has not finished spawning",
                }));
                continue;
            }
            Err(e) => {
                skipped.push(json!({
                    "id": job.id,
                    "reason": format!("failed to claim run slot: {e}"),
                }));
                continue;
            }
        };
        let run_id = match job.last_run.as_ref().and_then(|run| run.run_id.clone()) {
            Some(run_id) => run_id,
            None => {
                skipped.push(json!({
                    "id": job.id,
                    "reason": "claimed run has no run id",
                }));
                continue;
            }
        };
        publish_cron_started(&job, &run_id);
        if let Some((pid, start_time)) = previous_to_kill.into_inner() {
            if let Err(error) = terminate_previous_run(pid, start_time, job.owner_uid) {
                let mut result = failed_run(
                    &format_time(&now),
                    &now,
                    &format!("terminate previous run: {error}"),
                );
                result.run_id = Some(run_id.clone());
                let result_for_close = result.clone();
                if let Err(close_error) = update_job(&job.id, |mut current| {
                    if current
                        .last_run
                        .as_ref()
                        .and_then(|run| run.run_id.as_deref())
                        == Some(run_id.as_str())
                    {
                        current.last_run = Some(result_for_close);
                    }
                    Ok(current)
                }) {
                    tracing::warn!(
                        job_id = %job.id,
                        error = %close_error,
                        "failed to close cron run after overlap termination error"
                    );
                }
                skipped.push(json!({
                    "id": job.id,
                    "reason": error,
                }));
                publish_cron_result(&job, &result);
                continue;
            }
        }

        // Execute
        let mut result = execute_job(&job, &run_id);
        result.run_id = Some(run_id.clone());

        // Save log entry
        let log_error = save_run_log(&job.id, &result).err();

        // Phase 2: persist result + next_run atomically.
        let exec_status = result.status.clone();
        let result_for_close = result.clone();
        if let Err(close_error) = update_job(&job.id, |mut j| {
            if j.last_run.as_ref().and_then(|run| run.run_id.as_deref()) != Some(run_id.as_str()) {
                return Ok(j);
            }
            j.last_run = Some(result_for_close);
            if j.one_shot {
                j.enabled = false;
                j.next_run = None;
            } else {
                j.next_run = j.next_run();
            }
            Ok(j)
        }) {
            tracing::warn!(
                job_id = %job.id,
                error = %close_error,
                "failed to persist cron run result"
            );
        }
        if let Some(error) = log_error.as_deref() {
            tracing::warn!(job_id = %job.id, error = %error, "failed to persist cron run log");
        }
        publish_cron_result(&job, &result);

        executed.push(json!({
            "id": job.id,
            "status": exec_status,
            "log_error": log_error,
        }));
    }

    let processed = executed.len() + skipped.len();
    Ok(json!({
        "processed": processed,
        "executed": executed,
        "skipped": skipped,
    }))
}

fn publish_cron_started(job: &CronJob, run_id: &str) {
    if job.notify.as_deref().is_some_and(|m| !m.trim().is_empty()) {
        return;
    }
    let Some(owner_uid) = job.owner_uid.filter(|uid| *uid != 0) else {
        return;
    };
    let mut draft = crate::notifications::NotificationDraft::new(
        "cron",
        "cron.started",
        crate::notifications::Severity::Info,
        tr("Automation started", "自动化已启动"),
        tr(
            format!("{} is running.", job.display_title()),
            format!("“{}”正在运行。", job.display_title()),
        ),
    )
    .activity()
    .dedupe(format!("cron:{}:{run_id}:started", job.id));
    draft.job_id = Some(job.id.clone());
    publish_cron(owner_uid, &job.id, draft);
}

fn publish_cron_result(job: &CronJob, result: &CronRunResult) {
    let Some(owner_uid) = job.owner_uid.filter(|uid| *uid != 0) else {
        return;
    };
    // Direct reminders publish their own notification immediately, and prompt
    // automations enqueue an Agent task whose completion notification carries
    // the actual answer; skip emitting a duplicate generic completion toast.
    // A prompt run skipped because the previous one is still working is quiet.
    if result.status == "skipped" {
        return;
    }
    if result.status == "success"
        && (job.notify.as_deref().is_some_and(|m| !m.trim().is_empty())
            || job.prompt.as_deref().is_some_and(|p| !p.trim().is_empty()))
    {
        return;
    }
    let (kind, severity, title, body) = match result.status.as_str() {
        "success" => (
            "cron.completed",
            crate::notifications::Severity::Info,
            job.display_title().to_string(),
            result
                .stdout_tail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(200).collect::<String>())
                .unwrap_or_else(|| {
                    tr(
                        format!("{} finished.", job.display_title()),
                        format!("“{}”已完成。", job.display_title()),
                    )
                }),
        ),
        "timeout" => (
            "cron.timeout",
            crate::notifications::Severity::Error,
            tr(
                format!("{} timed out", job.display_title()),
                format!("“{}”已超时", job.display_title()),
            ),
            tr(
                format!("Automation `{}` exceeded its time limit.", job.id),
                format!("自动化“{}”超出了时间限制。", job.id),
            ),
        ),
        _ => (
            "cron.failed",
            crate::notifications::Severity::Error,
            tr(
                format!("{} failed", job.display_title()),
                format!("“{}”运行失败", job.display_title()),
            ),
            tr(
                format!("Automation `{}` failed. Open Automations for details.", job.id),
                format!("自动化“{}”运行失败。请打开“自动化”查看详情。", job.id),
            ),
        ),
    };
    let run_id = result.run_id.as_deref().unwrap_or("unknown");
    let mut draft =
        crate::notifications::NotificationDraft::new("cron", kind, severity, title, body)
            .dedupe(format!("cron:{}:{run_id}:{}", job.id, result.status));
    draft.presentation = Some(crate::notifications::NotificationPresentation {
        app_name: "Yu OS Automations".to_string(),
        icon: "com.yuos.Agent".to_string(),
        expire_ms: 10_000,
        transient: false,
        copy: None,
    });
    draft.job_id = Some(job.id.clone());
    draft
        .actions
        .push(crate::notifications::NotificationAction {
            id: "open-scheduled-task".to_string(),
            label: tr("View task", "查看任务").to_string(),
            uri: format!("yuos://agent/cron/{}", job.id),
        });
    publish_cron(owner_uid, &job.id, draft);
}

fn publish_cron_skipped(owner_uid: u32, job_id: &str, reason: &str) {
    if owner_uid == 0 {
        return;
    }
    let mut draft = crate::notifications::NotificationDraft::new(
        "cron",
        "cron.overlap_skipped",
        crate::notifications::Severity::Warning,
        tr("Scheduled task skipped", "已跳过定时任务"),
        tr(
            format!("Cron job `{job_id}` was skipped because another run is still active."),
            format!("定时任务“{job_id}”已跳过，因为另一次运行仍在进行。"),
        ),
    )
    .activity()
    .dedupe(format!("cron:{job_id}:skipped:{reason}"));
    draft.job_id = Some(job_id.to_string());
    publish_cron(owner_uid, job_id, draft);
}

fn publish_cron(owner_uid: u32, job_id: &str, draft: crate::notifications::NotificationDraft) {
    if let Err(error) = crate::yuosd::notifications::publish_for_owner(owner_uid, draft) {
        tracing::warn!(
            owner_uid,
            job_id,
            %error,
            "failed to publish cron notification"
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/cron.rs"));
}
