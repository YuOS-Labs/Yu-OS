//! Root side of the `external_agent` model tool.
//!
//! External coding agents (Copilot, Claude Code, Codex, ...) run under the
//! owner's desktop Agent bridge, never in a broker. This module forwards one
//! validated request to that bridge through the owner's private discovery
//! file and refuses sessions that do not belong to the calling conversation.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::agent::service::{Job, JobStatus, Store};
use crate::agent::tools::agents::ExternalRequest;

use super::phone_approvals::{ApprovalCode, Refusal};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ENDPOINT_BYTES: u64 = 4096;
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
pub(crate) const PROTOCOL_VERSION: &str = "6";
pub(crate) const VERSION_HEADER: &str = "x-yuos-agent-protocol-version";
pub(crate) const OTHER_VERSION: &str = "the desktop Agent bridge answered in another protocol version";
pub(super) const MALFORMED: &str = "the desktop Agent bridge reply is malformed";
const MAX_TITLE_CHARS: usize = 60;

pub(crate) struct Endpoint {
    pub(crate) port: u16,
    pub(crate) token: String,
}

fn owned_dir(path: &Path, uid: u32) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "the desktop Agent bridge is not running")?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o022 != 0 {
        return Err("the desktop Agent bridge runtime directory is not private to its owner".into());
    }
    Ok(())
}

#[cfg(not(test))]
fn runtime_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!("/run/user/{uid}"))
}

/// Unit tests look for a bridge only in their own temporary data directory, so
/// none can reach the one the developer is running.
#[cfg(test)]
fn runtime_dir(uid: u32) -> PathBuf {
    std::env::var_os("YUOS_DATA_DIR")
        .map(PathBuf::from)
        .filter(|data| data.starts_with(std::env::temp_dir()))
        .map_or_else(|| "/nonexistent".into(), |data| data.join(format!("run-user-{uid}")))
}

pub(crate) fn endpoint(uid: u32) -> Result<Endpoint, String> {
    let runtime = runtime_dir(uid);
    let dir = runtime.join("yuos-agent-bridge");
    owned_dir(&runtime, uid)?;
    owned_dir(&dir, uid)?;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("endpoint.json"))
        .map_err(|_| "the desktop Agent bridge is not running")?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 || metadata.len() > MAX_ENDPOINT_BYTES {
        return Err("the desktop Agent bridge endpoint is not private to its owner".into());
    }
    let mut body = String::new();
    file.read_to_string(&mut body).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&body).map_err(|_| "the desktop Agent bridge endpoint is invalid")?;
    let port = value["port"].as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0);
    let token = value["token"].as_str().filter(|token| token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    match (port, token) {
        (Some(port), Some(token)) if listener_owner(port) == Some(uid) => Ok(Endpoint { port, token: token.to_string() }),
        _ => Err("the desktop Agent bridge endpoint is invalid".into()),
    }
}

/// uid owning the loopback listener on `port`, so Root only talks to the
/// owner's own process.
fn listener_owner(port: u16) -> Option<u32> {
    let table = std::fs::read_to_string("/proc/net/tcp").ok()?;
    let local = format!("0100007F:{port:04X}");
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        (fields.get(1) == Some(&local.as_str()) && fields.get(3) == Some(&"0A"))
            .then(|| fields.get(7)?.parse().ok())
            .flatten()
    })
}

/// One answer of the bridge, whatever its status.
struct Reply {
    status: u16,
    version: Option<String>,
    value: Value,
}

impl Reply {
    fn accept(self) -> Result<Value, Refusal> {
        let Self { status, value, .. } = self;
        if (200..300).contains(&status) {
            return Ok(value);
        }
        let message = value["error"].as_str().map(str::to_owned);
        Err(Refusal {
            code: ApprovalCode::of(&value),
            message: message.unwrap_or_else(|| format!("the desktop Agent bridge refused the request ({status})")),
        })
    }
}

fn call(uid: u32, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Refusal> {
    exchange(uid, method, path, body)?.accept()
}

/// Whether an answer about an approval follows this protocol version. A 426
/// comes from a bridge that speaks another one, and says so in its body.
pub(crate) fn speaks_version(status: u16, version: Option<&str>) -> bool {
    status == 426 || version == Some(PROTOCOL_VERSION)
}

/// Whether the bridge said that the session itself no longer exists, which
/// also ends every request the session was waiting on.
pub(crate) fn session_gone(status: u16, error: &Value) -> bool {
    status == 404 && error["code"] == "not_found"
}

/// Like [`exchange`], for approvals: the answer must be in our version.
fn exchange_approval(uid: u32, method: &str, path: &str, body: Option<&Value>) -> Result<Reply, Refusal> {
    let reply = exchange(uid, method, path, body)?;
    if speaks_version(reply.status, reply.version.as_deref()) {
        Ok(reply)
    } else {
        Err(OTHER_VERSION.into())
    }
}

fn exchange(uid: u32, method: &str, path: &str, body: Option<&Value>) -> Result<Reply, Refusal> {
    let endpoint = endpoint(uid)?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT).map_err(|_| "the desktop Agent bridge is not reachable")?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(|error| error.to_string())?;
    stream.set_write_timeout(Some(TIMEOUT)).map_err(|error| error.to_string())?;
    let body = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{method} /api{path} HTTP/1.0\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n{VERSION_HEADER}: {PROTOCOL_VERSION}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        endpoint.token,
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
    let mut response = Vec::new();
    stream
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut response)
        .map_err(|error| format!("reading the desktop Agent bridge reply: {error}"))?;
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").ok_or(MALFORMED)?;
    let status: u16 = head.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
    let value: Value = if body.trim().is_empty() { Value::Null } else { serde_json::from_str(body).unwrap_or(Value::String(body.to_string())) };
    let version = head
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case(VERSION_HEADER))
        .map(|(_, value)| value.trim().to_string());
    Ok(Reply { status, version, value })
}

pub(crate) fn valid_session_id(id: &str) -> Result<(), String> {
    if id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("unknown external agent session".into())
    }
}

/// The session, provided it was started from conversation `parent`.
fn owned_session(uid: u32, parent: &str, session: &str) -> Result<Value, String> {
    valid_session_id(session)?;
    let value = call(uid, "GET", &format!("/external-agents/sessions/{session}"), None)?;
    if value["parent_id"].as_str() != Some(parent) {
        return Err("that external agent session belongs to another conversation".into());
    }
    Ok(value)
}

/// The permission request `request_id` that `session` is waiting on.
pub(super) fn pending_permission(uid: u32, session: &str, request_id: &str) -> Result<Value, Refusal> {
    let not_pending = || Refusal::new(ApprovalCode::NotPending, "the permission request is no longer pending");
    valid_session_id(session)?;
    let reply = exchange_approval(uid, "GET", &format!("/external-agents/sessions/{session}/status"), None)?;
    if session_gone(reply.status, &reply.value) {
        return Err(not_pending());
    }
    let status = reply.accept()?;
    status["pending_permissions"]
        .as_array()
        .ok_or(MALFORMED)?
        .iter()
        .find(|request| request["request_id"].as_str() == Some(request_id))
        .cloned()
        .ok_or_else(not_pending)
}

/// Allow `option_id`, provided the request still describes the operation with
/// digest `operation_sha256`; the bridge compares them as it takes the request.
pub(super) fn decide_permission(
    uid: u32,
    session: &str,
    request_id: &str,
    option_id: &str,
    operation_sha256: &str,
) -> Result<(), Refusal> {
    valid_session_id(session)?;
    exchange_approval(
        uid,
        "POST",
        &format!("/external-agents/sessions/{session}/permission"),
        Some(&json!({ "request_id": request_id, "option_id": option_id, "operation_sha256": operation_sha256 })),
    )?
    .accept()
    .map(drop)
}

fn title(message: &str) -> String {
    let line = message.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
    let mut title: String = line.chars().take(MAX_TITLE_CHARS).collect();
    if line.chars().count() > MAX_TITLE_CHARS {
        title.push('…');
    }
    title
}

/// Queue `message` in `session`; the bridge reports the outcome back.
fn prompt(uid: u32, session: &str, message: &str, images: &Value) -> Result<(), String> {
    call(
        uid,
        "POST",
        &format!("/external-agents/sessions/{session}/prompt"),
        Some(&json!({ "text": message, "attachments": images, "report": true })),
    )?;
    Ok(())
}

/// The images the user attached to this turn, or else to the conversation's
/// latest earlier message that had some.
fn conversation_images(store: &Store, job: &Job) -> Result<Value, String> {
    let mut images = job.attachments.clone();
    if images.is_empty() {
        images = store
            .list_bucket_for_owner(JobStatus::Ok, None, job.owner_uid)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|earlier| earlier.session_id == job.session_id && !earlier.attachments.is_empty())
            .map(|earlier| earlier.attachments)
            .ok_or("the user has not attached an image in this conversation")?;
    }
    Ok(images
        .iter()
        .map(|image| json!({ "name": image.name, "media_type": image.media_type, "data": image.data }))
        .collect())
}

pub(super) fn handle(store: &Store, job: &Job, parent: &str, request: ExternalRequest) -> Result<Value, String> {
    let uid = job.owner_uid.ok_or("the task has no owner")?;
    let images = |include: bool| if include { conversation_images(store, job) } else { Ok(json!([])) };
    match request {
        ExternalRequest::List => {
            let agents = call(uid, "GET", "/external-agents", None)?;
            let sessions = call(uid, "GET", "/external-agents/sessions", None)?;
            let sessions: Vec<Value> = sessions
                .as_array()
                .into_iter()
                .flatten()
                .filter(|session| session["parent_id"].as_str() == Some(parent))
                .map(|session| json!({
                    "session": session["id"],
                    "agent": session["agent"],
                    "title": session["title"],
                    "cwd": session["cwd"],
                    "running": session["running"],
                }))
                .collect();
            Ok(json!({ "agents": agents, "sessions": sessions }))
        }
        ExternalRequest::Start { agent, message, cwd, include_images } => {
            crate::agent::tools::agents::validate_message(&message)?;
            let images = images(include_images)?;
            let created = call(
                uid,
                "POST",
                "/external-agents/sessions",
                Some(&json!({ "agent": agent, "cwd": cwd, "parent_id": parent, "title": title(&message) })),
            )?;
            let session = created["id"].as_str().ok_or("the desktop Agent bridge omitted the session")?.to_string();
            prompt(uid, &session, &message, &images)?;
            Ok(json!({ "session": session, "agent": created["agent"], "cwd": created["cwd"] }))
        }
        ExternalRequest::Send { session, message, include_images } => {
            crate::agent::tools::agents::validate_message(&message)?;
            owned_session(uid, parent, &session)?;
            prompt(uid, &session, &message, &images(include_images)?)?;
            Ok(json!({ "session": session, "queued": true }))
        }
        ExternalRequest::Status { session } => {
            let record = owned_session(uid, parent, &session)?;
            let mut status = call(uid, "GET", &format!("/external-agents/sessions/{session}/status"), None)?;
            status["agent"] = record["agent"].clone();
            Ok(status)
        }
        ExternalRequest::Cancel { session } => {
            owned_session(uid, parent, &session)?;
            call(uid, "POST", &format!("/external-agents/sessions/{session}/cancel"), None)?;
            Ok(json!({ "session": session, "cancelled": true }))
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/yuosd/external_agents.rs"));
}
