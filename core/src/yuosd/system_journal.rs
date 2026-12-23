use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::service::{Job, JobStatus, Store};
use crate::approvals::{Request as ApprovalRequest, Resolved as ResolvedApproval};
use crate::audit_policy::{self, ProtocolFailureFacts, RequestFacts, ResponseFacts};

use super::client_identity::ClientIdentity;
use super::context_events::{optional_string, optional_timestamp};

/// How much of a journal file one read holds in memory.
const BLOCK: u64 = 1024 * 1024;

/// How long one query may search before it returns what it has.
const QUERY_TIME: Duration = Duration::from_secs(10);

/// Which operations a read wants. `since` is inclusive, `until` is not.
#[derive(Default)]
pub(crate) struct Filter {
    pub owner_uid: Option<u32>,
    /// The Workspace the reader works in. Tasks of other Workspaces are left
    /// out; without one, every task is included.
    pub workspace: Option<String>,
    pub source: Option<String>,
    pub operation: Option<String>,
    /// Lowercase text the record must contain.
    pub text: Option<String>,
    pub failed: bool,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    pub deadline: Option<Instant>,
}

impl Filter {
    fn read(&self, line: &[u8]) -> Option<Value> {
        if let Some(text) = &self.text {
            if !String::from_utf8_lossy(line).to_lowercase().contains(text) {
                return None;
            }
        }
        let record: Value = serde_json::from_slice(line).ok()?;
        let is = |key: &str, wanted: &Option<String>| {
            wanted.is_none() || record.get(key).and_then(Value::as_str) == wanted.as_deref()
        };
        let wanted = is("source", &self.source)
            && is("operation", &self.operation)
            && !(self.failed && record.get("ok").and_then(Value::as_bool) != Some(false))
            && operation_visible_to(&record, self.owner_uid)
            && (self.workspace.is_none()
                || record["workspace_id"].is_null()
                || is("workspace_id", &self.workspace));
        wanted.then_some(record)
    }
}

/// Journal the broker's own view of a dispatched request.
///
/// This journal is a user-visible projection that also feeds agent
/// context, so it is handed exactly the [`RequestFacts`] the broker
/// audit log receives. Neither sink can see the raw `params`. Only this
/// one stores the text of a failure.
pub fn record_yuosd_request(
    request: &RequestFacts,
    outcome: &ResponseFacts,
    duration: Duration,
    client: &ClientIdentity,
) {
    let _ = append(yuosd_request_record(request, outcome, duration, client));
}

fn yuosd_request_record(
    request: &RequestFacts,
    outcome: &ResponseFacts,
    duration: Duration,
    client: &ClientIdentity,
) -> Value {
    json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "yuosd.request",
        "operation": request.command,
        "ok": outcome.ok,
        "duration_ms": duration.as_millis(),
        "client": client,
        "request": request,
        "error": error_value(outcome),
    })
}

/// The stored facts of a failure, and its text.
fn error_value(outcome: &ResponseFacts) -> Value {
    let mut value = json!(outcome.error);
    if let Some(error) = &outcome.error {
        value["text"] = json!(error.text);
    }
    value
}

pub fn record_protocol_failure(
    request: &ProtocolFailureFacts,
    outcome: &ResponseFacts,
    duration: Duration,
    client: &ClientIdentity,
) {
    let _ = append(protocol_failure_record(request, outcome, duration, client));
}

fn protocol_failure_record(
    request: &ProtocolFailureFacts,
    outcome: &ResponseFacts,
    duration: Duration,
    client: &ClientIdentity,
) -> Value {
    json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "yuosd.protocol-failure",
        "operation": request.class,
        "ok": outcome.ok,
        "duration_ms": duration.as_millis(),
        "client": client,
        "request": request,
        "error": error_value(outcome),
    })
}

pub fn record_cap_decision(entry: &Value) {
    let record = json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "caps.require",
        "operation": entry.get("verb").cloned().unwrap_or(Value::Null),
        "ok": entry
            .get("decision")
            .and_then(Value::as_str)
            .map(|decision| decision == "allow")
            .unwrap_or(false),
        "session_id": entry.get("session_id").cloned().unwrap_or(Value::Null),
        "pid": entry.get("pid").cloned().unwrap_or(Value::Null),
        "agent": entry.get("agent").cloned().unwrap_or(Value::Null),
        "verb": entry.get("verb").cloned().unwrap_or(Value::Null),
        "scope": entry.get("scope").cloned().unwrap_or(Value::Null),
        "target_resource": entry.get("target_resource").cloned().unwrap_or(Value::Null),
        "decision": entry.get("decision").cloned().unwrap_or(Value::Null),
        "reason": entry.get("reason").cloned().unwrap_or(Value::Null),
        "hint": entry.get("hint").cloned().unwrap_or(Value::Null),
        "risk": entry.get("risk").cloned().unwrap_or(Value::Null),
        "approval": entry.get("approval").cloned().unwrap_or(Value::Null),
        "mode": entry.get("mode").cloned().unwrap_or(Value::Null),
        "owner_uid": entry.get("owner_uid").cloned().unwrap_or(Value::Null),
    });
    let _ = append(record);
}

pub fn record_approval_request(request: &ApprovalRequest) {
    let _ = append(approval_request_record(request));
}

fn approval_request_record(request: &ApprovalRequest) -> Value {
    json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "permission.request",
        "operation": &request.verb,
        "ok": true,
        "approval_id": audit_policy::safe_reference(&request.id),
        "session_id": audit_policy::safe_reference(&request.session),
        "verb": &request.verb,
        "scope": &request.scope,
        "risk": request.risk,
        "consent_context": request.context,
        "operation_digest": &request.operation_digest,
        "task_id": request.execution.as_ref()
            .map(|execution| audit_policy::safe_identity(&execution.identity.task_id)),
        "worker_pid": request.execution.as_ref()
            .map(|execution| execution.identity.worker_pid),
        "worker_start_time_ticks": request.execution.as_ref()
            .and_then(|execution| execution.identity.worker_start_time_ticks),
        "lease": request.execution.as_ref()
            .map(|execution| audit_policy::text_digest(&execution.identity.lease_nonce)),
        "request_expires_at": request.execution.as_ref()
            .map(|execution| execution.expires_at),
        "request_generation": request.execution.as_ref()
            .map(|execution| execution.generation),
        // Free text the requester supplied for the user's prompt; the
        // approvals store keeps it, this projection does not.
        "reason": audit_policy::text_digest(&request.reason),
        "requester": &request.requester,
        "owner_uid": request.owner_uid,
    })
}

pub fn record_approval_decision(resolved: &ResolvedApproval) -> Result<(), String> {
    append(approval_decision_record(resolved))
}

fn approval_decision_record(resolved: &ResolvedApproval) -> Value {
    json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "permission.decision",
        "operation": &resolved.request.verb,
        "ok": resolved.decision.outcome == crate::approvals::Outcome::Approved,
        "approval_id": audit_policy::safe_reference(&resolved.request.id),
        "session_id": audit_policy::safe_reference(&resolved.request.session),
        "verb": &resolved.request.verb,
        "scope": &resolved.request.scope,
        "outcome": resolved.decision.outcome,
        "duration": resolved.decision.duration,
        "decided_by": &resolved.decision.decided_by,
        "risk": resolved.request.risk,
        "consent_context": resolved.request.context,
        "operation_digest": &resolved.request.operation_digest,
        "task_id": resolved.request.execution.as_ref()
            .map(|execution| audit_policy::safe_identity(&execution.identity.task_id)),
        "worker_pid": resolved.request.execution.as_ref()
            .map(|execution| execution.identity.worker_pid),
        "worker_start_time_ticks": resolved.request.execution.as_ref()
            .and_then(|execution| execution.identity.worker_start_time_ticks),
        "lease": resolved.request.execution.as_ref()
            .map(|execution| audit_policy::text_digest(&execution.identity.lease_nonce)),
        "request_expires_at": resolved.request.execution.as_ref()
            .map(|execution| execution.expires_at),
        "request_generation": resolved.request.execution.as_ref()
            .map(|execution| execution.generation),
        "grant": resolved.decision.grant.as_ref().map(|grant| json!({
            "reference": grant.reference,
            "expires_at": grant.expires_at,
            "uses_remaining": grant.uses_remaining,
            "generation": grant.generation,
        })),
        "restoration": resolved.decision.restoration.as_ref().map(|binding| json!({
            "reference": binding.reference,
            "generation": binding.generation,
            "until_revoked": true,
        })),
        // The approver's free-text note is never journalled.
        "note": resolved
            .decision
            .note
            .as_deref()
            .map(audit_policy::text_digest),
        "owner_uid": resolved.request.owner_uid,
    })
}

pub fn record_task_event(event: &'static str, job: &Job) {
    let _ = append(task_event_record(event, job));
}

pub fn record_notification_event(
    operation: &'static str,
    notification: &crate::notifications::Notification,
) {
    let record = json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "notification.service",
        "operation": operation,
        "ok": true,
        "notification_id": notification.id,
        "notification_source": notification.source,
        "notification_kind": notification.kind,
        "severity": notification.severity,
        "state": notification.state,
        "owner_uid": notification.owner_uid,
        "task_id": notification.task_id,
        "session_id": notification.session_id,
        "job_id": notification.job_id,
    });
    let _ = append(record);
}

/// Put one event of the root-only audit log on the owner's timeline too.
pub fn record_audited(mut record: Value) {
    record["ts"] = json!(Utc::now());
    record["event"] = json!("system.operation");
    if let Err(error) = append(record) {
        tracing::error!(%error, "failed to journal an audited event");
    }
}

fn task_event_record(event: &'static str, job: &Job) -> Value {
    let mut error = json!(audit_policy::optional_text_digest(job.error.as_deref()));
    // Worker failures can quote the prompt, and a temporary chat leaves
    // nothing behind.
    if let (Some(message), false) = (&job.error, job.temporary) {
        error["text"] = json!(audit_policy::error_text(message));
    }
    json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "yuosd.task",
        "operation": event,
        "ok": job.error.is_none(),
        "job_id": audit_policy::safe_identity(&job.id),
        "status": job.status.as_str(),
        "job_schema_version": job.schema_version,
        "execution_phase": job.execution_phase.as_str(),
        "execution_generation": job.execution_generation.as_deref().map(audit_policy::safe_identity),
        "session_id": job.session_id.as_deref().map(audit_policy::safe_reference),
        "workspace_id": job.workspace_id,
        "worker_pid": job.worker_pid,
        "worker_start_time_ticks": job.worker_start_time_ticks,
        "provider": job.provider.as_deref().map(audit_policy::safe_identity),
        "requested_model": job.requested_model.as_deref().map(audit_policy::safe_identity),
        "model": job.model.as_deref().map(audit_policy::safe_identity),
        "error": error,
        "owner_uid": job.owner_uid,
        "client_source": job.client.source.as_str(),
        "attended": job.client.attended,
        "local": job.client.local,
    })
}

pub fn record_power_intent(action: &str, owner_uid: u32, session_id: &str, review_id: Option<&str>) -> Result<(), String> {
    let mut entry = json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "system.power",
        "operation": action,
        "phase": "intent",
        "ok": true,
        "session_id": session_id,
        "owner_uid": owner_uid,
    });
    if let Some(review_id) = review_id {
        entry["review_id"] = json!(audit_policy::safe_reference(review_id));
    }
    append(entry)
}

/// Surface a session-journal alarm on the user-visible timeline.
///
/// This is one of the three independent legs of
/// [`crate::session::journal::alarm`]: it deliberately does not go
/// through the journal, so "the journal cannot record" is still
/// something an operator sees. `class` and `detail` are produced by the
/// journal from stable strings and counters, never from a caller.
pub fn record_journal_alarm(class: &str, partition: &str, detail: &str) {
    let _ = append(json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "session.journal",
        "operation": class,
        "ok": false,
        "partition": audit_policy::safe_reference(partition),
        "detail": detail,
    }));
}

/// Journal the broker's own view of a durable mutation, as a reference
/// into the chain rather than a second copy of it.
///
/// The journal owns the ordering and the outcome. What lands here is
/// the pointer an operator follows — partition, sequence and operation
/// — so the two records cannot drift apart the way two independent
/// writes would.
pub fn record_journal_mutation(
    command: &'static str,
    partition: &str,
    operation: &str,
    start_seq: u64,
    status: &'static str,
    owner_uid: u32,
) {
    let _ = append(json!({
        "ts": Utc::now(),
        "event": "system.operation",
        "source": "session.journal.mutation",
        "operation": command,
        "ok": status == "committed",
        "journal": {
            "partition": audit_policy::safe_reference(partition),
            "operation": audit_policy::safe_identity(operation),
            "start_seq": start_seq,
            "status": status,
        },
        "owner_uid": owner_uid,
    }));
}

pub fn query(params: Value) -> Result<Value, String> {
    query_with_owner(params, None, None)
}

pub fn query_for_client(params: Value, client: &ClientIdentity) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let owner_uid = (uid != 0).then_some(uid);
    query_with_owner(params, owner_uid, caller_workspace(client, owner_uid)?)
}

/// The Workspace of the Agent task that sent a request. Any other caller, and
/// a task outside a Workspace, has none.
fn caller_workspace(
    client: &ClientIdentity,
    owner_uid: Option<u32>,
) -> Result<Option<String>, String> {
    let Some(pid) = client.pid else {
        return Ok(None);
    };
    let running = Store::open_default()
        .and_then(|store| store.list_bucket_for_owner(JobStatus::Running, None, owner_uid))
        .map_err(|error| format!("failed to read running tasks: {error}"))?;
    Ok(running
        .into_iter()
        .find(|job| {
            job.worker_pid
                .is_some_and(|worker| crate::proc::process_descends_from(pid, worker))
        })
        .and_then(|job| job.workspace_id))
}

fn query_with_owner(
    params: Value,
    owner_uid: Option<u32>,
    workspace: Option<String>,
) -> Result<Value, String> {
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(100)
        .clamp(1, 1_000);
    let filter = Filter {
        owner_uid,
        workspace,
        source: optional_string(&params, "source"),
        operation: optional_string(&params, "operation"),
        text: optional_string(&params, "text").map(|text| text.to_lowercase()),
        failed: params
            .get("failed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        since: optional_timestamp(&params, "since")?,
        until: optional_timestamp(&params, "until")?,
        deadline: Some(Instant::now() + QUERY_TIME),
    };
    let (operations, next_until) = recent_operations(limit, &filter)?;
    Ok(json!({
        "schema": 1,
        "path": crate::paths::system_operations_log_path(),
        "limit": limit,
        "source": filter.source,
        "operations": operations,
        "next_until": next_until,
    }))
}

pub fn context_payload(limit: usize) -> Value {
    let (operations, _) = recent_operations(limit, &Filter::default()).unwrap_or_default();
    json!({
        "path": crate::paths::system_operations_log_path(),
        "recent": operations,
        "recent_limit": limit,
    })
}

fn append(record: Value) -> Result<(), String> {
    let line = serde_json::to_string(&record).map_err(|err| err.to_string())?;
    let path = crate::paths::system_operations_log_path();
    crate::filelock::append_locked(&path, &line).map_err(|err| {
        format!(
            "failed to write system operation journal {}: {err}",
            path.display()
        )
    })
}

/// The newest `limit` matches, oldest first, and where the next page starts.
fn recent_operations(
    limit: usize,
    filter: &Filter,
) -> Result<(VecDeque<Value>, Option<DateTime<Utc>>), String> {
    let mut operations = VecDeque::new();
    let next_until = scan(filter, |_, record| {
        operations.push_front(record);
        operations.len() < limit
    })?;
    Ok((operations, next_until))
}

/// Hand matching records to `visit`, newest first, until it returns false.
///
/// Returns the time of the last record examined when more may follow it: the
/// `until` that continues the read.
pub(crate) fn scan(
    filter: &Filter,
    mut visit: impl FnMut(DateTime<Utc>, Value) -> bool,
) -> Result<Option<DateTime<Utc>>, String> {
    let mut stopped_at = None;
    for path in journal_files()? {
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(format!(
                    "failed to read system operation journal {}: {err}",
                    path.display()
                ));
            }
        };
        let read_all = read_backward(&mut file, filter.until, |line| {
            let Some(ts) = timestamp(line) else {
                return true;
            };
            if filter.until.is_some_and(|until| ts >= until) {
                return true;
            }
            if filter.since.is_some_and(|since| ts < since) {
                return false;
            }
            let more = match filter.read(line) {
                Some(record) => visit(ts, record),
                None => true,
            };
            let in_time = filter
                .deadline
                .is_none_or(|deadline| Instant::now() < deadline);
            if more && in_time {
                return true;
            }
            stopped_at = Some(ts);
            false
        })
        .map_err(|err| {
            format!(
                "failed to read system operation journal {}: {err}",
                path.display()
            )
        })?;
        if !read_all {
            break;
        }
    }
    Ok(stopped_at)
}

/// The day the journal starts.
pub(crate) fn first_day() -> Result<Option<NaiveDate>, String> {
    for path in journal_files()?.iter().rev() {
        let first = match File::open(path) {
            Ok(mut file) => next_record(&mut file, 0),
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => Err(err),
        };
        let first = first.map_err(|err| {
            format!(
                "failed to read system operation journal {}: {err}",
                path.display()
            )
        })?;
        if let Some((_, ts)) = first {
            return Ok(Some(ts.date_naive()));
        }
    }
    Ok(None)
}

/// Hand lines to `visit` from the end of the file, or from `until`, until it
/// returns false. True when the start of the file was reached.
fn read_backward(
    file: &mut File,
    until: Option<DateTime<Utc>>,
    mut visit: impl FnMut(&[u8]) -> bool,
) -> io::Result<bool> {
    let mut end = file.metadata()?.len();
    if let Some(until) = until {
        end = first_at_or_after(file, until, end)?;
    }
    let mut cut_line = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(BLOCK);
        let mut block = vec![0; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut block)?;
        block.append(&mut cut_line);
        // The first line usually begins in the block before this one.
        let first_whole = match (start, block.iter().position(|byte| *byte == b'\n')) {
            (0, _) => 0,
            (_, Some(newline)) => newline + 1,
            (_, None) => block.len(),
        };
        for line in block[first_whole..].rsplit(|byte| *byte == b'\n') {
            if !line.is_empty() && !visit(line) {
                return Ok(false);
            }
        }
        block.truncate(first_whole);
        cut_line = block;
        end = start;
    }
    Ok(true)
}

/// A line start with nothing older than `until` after it, by bisection:
/// records are appended in time order.
fn first_at_or_after(file: &mut File, until: DateTime<Utc>, end: u64) -> io::Result<u64> {
    let (mut low, mut high) = (0, end);
    while high - low > BLOCK {
        let middle = low + (high - low) / 2;
        match next_record(file, middle)? {
            Some((_, ts)) if ts < until => low = middle,
            Some((at, _)) if at < high => high = at,
            _ => break,
        }
    }
    Ok(high)
}

/// The first record that starts after `from`, with its offset.
fn next_record(file: &mut File, from: u64) -> io::Result<Option<(u64, DateTime<Utc>)>> {
    file.seek(SeekFrom::Start(from))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut at = from + reader.read_until(b'\n', &mut line)? as u64;
    loop {
        line.clear();
        let length = reader.read_until(b'\n', &mut line)? as u64;
        if length == 0 {
            return Ok(None);
        }
        if let Some(ts) = timestamp(&line) {
            return Ok(Some((at, ts)));
        }
        at += length;
    }
}

fn timestamp(line: &[u8]) -> Option<DateTime<Utc>> {
    #[derive(Deserialize)]
    struct Stamp {
        ts: DateTime<Utc>,
    }
    serde_json::from_slice::<Stamp>(line)
        .ok()
        .map(|stamp| stamp.ts)
}

/// Every weekly file, newest first, then the one from before the split.
fn journal_files() -> Result<Vec<PathBuf>, String> {
    let dir = crate::paths::data_dir().join("yuosd");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("failed to list {}: {err}", dir.display())),
    };
    let mut names = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("system-operations-") && name.ends_with(".jsonl"))
        .collect::<Vec<_>>();
    names.sort_unstable_by(|a, b| b.cmp(a));
    names.push("system-operations.jsonl".to_string());
    Ok(names.into_iter().map(|name| dir.join(name)).collect())
}

fn operation_visible_to(value: &Value, owner_uid: Option<u32>) -> bool {
    let Some(uid) = owner_uid else {
        return true;
    };
    value
        .pointer("/client/uid")
        .and_then(Value::as_u64)
        .is_some_and(|value| value == uid as u64)
        || value
            .get("owner_uid")
            .and_then(Value::as_u64)
            .is_some_and(|value| value == uid as u64)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/system_journal.rs"
    ));
}
