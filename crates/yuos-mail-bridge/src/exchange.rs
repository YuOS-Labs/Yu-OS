//! Mail protocol validation, message reference binding, and Thunderbird socket exchange.

use base64::Engine;
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

use crate::{MAIL_APP, MAIL_PROTOCOL_VERSION, MAIL_PUBLISHER, MAIL_ROOT};

pub const MAX_ATTACHMENT: u64 = 16 * 1024 * 1024;
const BODY_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExchangeError {
    Execution(String),
    Unavailable(String),
    Indeterminate(String),
    Authorization(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailRequest {
    pub action: String,
    #[serde(default)]
    pub account: Option<String>,
    pub args: Map<String, Value>,
    pub deadline_unix_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentDownload {
    pub output_path: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug)]
pub struct ExchangeOutput {
    pub result: Value,
    pub attachment: Option<AttachmentDownload>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtocolMarker {
    version: u32,
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BridgeResponse {
    version: u32,
    id: String,
    ok: bool,
    dispatched: bool,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<String>,
}

/// Prefilter for a Mail package identity before full provenance verification.
pub fn is_mail_identity(
    is_app: bool,
    id: &str,
    publisher_key_id: Option<&str>,
    has_developer_path: bool,
) -> bool {
    is_app
        && id == MAIL_APP
        && publisher_key_id == Some(MAIL_PUBLISHER)
        && !has_developer_path
}

pub fn is_installed_mail_identity(
    root: &Path,
    is_app: bool,
    id: &str,
    publisher_key_id: Option<&str>,
    has_developer_path: bool,
) -> bool {
    root == Path::new(MAIL_ROOT)
        && is_mail_identity(is_app, id, publisher_key_id, has_developer_path)
}

pub fn check_protocol_marker(marker: &[u8]) -> Result<(), ExchangeError> {
    if marker.len() > 128
        || !serde_json::from_slice::<ProtocolMarker>(marker)
            .is_ok_and(|marker| marker.version == MAIL_PROTOCOL_VERSION)
    {
        return Err(ExchangeError::Unavailable(
            "Mail App private protocol version does not match Yu OS".into(),
        ));
    }
    Ok(())
}

pub fn mailbox_command(command: &str) -> Option<&str> {
    match command {
        "native_message" => Some("read"),
        "accounts" | "folders" | "list" | "search" | "read" | "native_draft" | "send"
        | "draft_save" | "draft_send" | "attachment_download" | "sync" => Some(command),
        _ => None,
    }
}

fn account(raw: &str) -> Result<(), String> {
    let (profile, native) = raw
        .split_once(':')
        .ok_or("Mail account must include its profile id")?;
    let parsed = uuid::Uuid::parse_str(profile).map_err(|_| "invalid Mail profile id")?;
    if parsed.to_string() != profile
        || native.is_empty()
        || native.len() > 64
        || !native
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        return Err("invalid Thunderbird account identifier".into());
    }
    Ok(())
}

fn text<'a>(args: &'a Map<String, Value>, key: &str, limit: usize) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= limit && !value.contains('\0'))
        .ok_or_else(|| format!("Mail requires bounded nonempty `{key}`"))
}

fn message_account(id: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(id)
        .map_err(|_| "Mail message id is not a canonical reference")?;
    let parts: Vec<String> = serde_json::from_slice(&bytes)
        .map_err(|_| "Mail message id is not a canonical reference")?;
    if parts.len() != 3
        || parts
            .iter()
            .any(|part| part.is_empty() || part.len() > 4096)
    {
        return Err("Mail message reference is invalid".into());
    }
    account(&parts[0])?;
    Ok(parts[0].clone())
}

/// Validate a Mail request and return the exact attachment output path when
/// `attachment_download` requires an `fs.write` capability check.
pub fn prepare(request: &MailRequest) -> Result<Option<String>, String> {
    let args = &request.args;
    let action = request.action.as_str();
    let allowed: &[&str] = match action {
        "accounts" | "folders" => &[],
        "list" => &["folder", "max_results", "unread"],
        "search" => &["query", "max_results", "folder"],
        "read" | "native_draft" => &["id"],
        "sync" => &["cursor", "reset"],
        "send" => &["to", "cc", "subject", "body"],
        "draft_save" => &["id", "source_account", "to", "cc", "subject", "body"],
        "draft_send" => &["id", "sender_account", "review", "confirm"],
        "attachment_download" => &["id", "attachment", "output", "max_bytes"],
        _ => return Err("unknown Mail action".into()),
    };
    if args.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("Mail action has unknown arguments".into());
    }
    if request.deadline_unix_ms == 0 {
        return Err("Mail deadline must be a positive integer".into());
    }
    if action == "accounts" {
        if request.account.is_some() {
            return Err("account enumeration cannot select an account".into());
        }
        return Ok(None);
    }
    let selected = request
        .account
        .as_ref()
        .ok_or("Mail requires an explicit account")?
        .as_str();
    account(selected)?;
    if let Some(value) = args.get("max_results") {
        if !value
            .as_u64()
            .is_some_and(|value| (1..=100).contains(&value))
        {
            return Err("Mail max_results must be between 1 and 100".into());
        }
    }
    for key in ["unread", "reset"] {
        if args.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(format!("Mail `{key}` must be boolean"));
        }
    }
    if args
        .get("cursor")
        .is_some_and(|value| value.as_u64().is_none())
    {
        return Err("Mail cursor must be a nonnegative integer".into());
    }
    if args.contains_key("folder") {
        text(args, "folder", 4096)?;
    }
    if action == "search" {
        text(args, "query", 4096)?;
    }
    if matches!(action, "send" | "draft_save") {
        for key in ["to", "subject", "body"] {
            let value = args
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| value.len() <= if key == "body" { BODY_BYTES } else { 4096 })
                .filter(|value| !value.contains('\0'))
                .ok_or_else(|| format!("Mail requires bounded string `{key}`"))?;
            if key == "to" && value.trim().is_empty() {
                return Err("Mail recipient list cannot be empty".into());
            }
            if key != "body" && value.contains(['\r', '\n']) {
                return Err("Mail recipient and subject headers cannot contain newlines".into());
            }
        }
        if let Some(cc) = args.get("cc") {
            if !cc
                .as_str()
                .is_some_and(|value| value.len() <= 4096 && !value.contains(['\r', '\n', '\0']))
            {
                return Err("Mail cc must be a bounded header without newlines".into());
            }
        }
    }
    if action == "draft_save" && args.contains_key("source_account") && !args.contains_key("id") {
        return Err("A draft source account requires the stored draft id".into());
    }
    if matches!(
        action,
        "read" | "native_draft" | "draft_send" | "attachment_download"
    ) || (action == "draft_save" && args.contains_key("id"))
    {
        let source = message_account(text(args, "id", 8192)?)?;
        if action == "draft_save" {
            let declared = text(args, "source_account", 128)?;
            account(declared)?;
            if declared != source {
                return Err("Draft replacement requires its matching source account".into());
            }
            if declared.split_once(':').unwrap().0 != selected.split_once(':').unwrap().0 {
                return Err("Draft and sender must use the same Thunderbird profile".into());
            }
        } else if source != selected {
            return Err("Mail message reference belongs to a different account".into());
        }
    }
    if action == "draft_send" {
        let sender = text(args, "sender_account", 128)?;
        account(sender)?;
        if sender.split_once(':').unwrap().0 != selected.split_once(':').unwrap().0 {
            return Err("Mail sender and draft must belong to the same Thunderbird profile".into());
        }
        if args.get("confirm") != Some(&Value::Bool(true)) {
            return Err("draft send requires explicit confirmation".into());
        }
        let review = text(args, "review", 71)?;
        if review.len() != 71
            || !review.starts_with("sha256:")
            || !review[7..].bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("draft send requires a SHA-256 review fingerprint".into());
        }
    }
    if action == "attachment_download" {
        let attachment = text(args, "attachment", 128)?;
        if !attachment
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("Mail attachment must be a native MIME part identifier".into());
        }
        let output = text(args, "output", 4096)?;
        #[cfg(unix)]
        let is_abs = Path::new(output).is_absolute();
        #[cfg(not(unix))]
        let is_abs = output.starts_with('/') || Path::new(output).is_absolute();
        if !is_abs {
            return Err("Mail attachment output must be absolute".into());
        }
        if !args
            .get("max_bytes")
            .and_then(Value::as_u64)
            .is_some_and(|value| (1..=MAX_ATTACHMENT).contains(&value))
        {
            return Err("Mail attachment limit must be between 1 and 16777216".into());
        }
        return Ok(Some(output.to_string()));
    }
    Ok(None)
}

pub fn decode_attachment(
    result: &mut Value,
    output_path: String,
    limit: u64,
) -> Result<Option<AttachmentDownload>, ExchangeError> {
    if result.get("error").is_some() {
        return Ok(None);
    }
    let encoded = result["data"]
        .as_str()
        .ok_or_else(|| ExchangeError::Execution("Mail attachment content is missing".into()))?;
    if encoded.len() as u64 > limit.div_ceil(3) * 4 {
        return Err(ExchangeError::Execution(
            "Mail attachment exceeds the requested byte limit".into(),
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| ExchangeError::Execution("Mail attachment encoding is invalid".into()))?;
    if bytes.len() as u64 > limit {
        return Err(ExchangeError::Execution(
            "Mail attachment exceeds the requested byte limit".into(),
        ));
    }
    let sha256 = format!("sha256:{:x}", Sha256::digest(&bytes));
    if let Some(object) = result.as_object_mut() {
        object.remove("data");
    }
    Ok(Some(AttachmentDownload {
        output_path,
        bytes,
        sha256,
    }))
}

#[cfg(target_os = "linux")]
pub fn now_ms() -> Result<u64, ExchangeError> {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .map_err(|_| ExchangeError::Unavailable("system clock precedes the Unix epoch".into()))
}

#[cfg(target_os = "linux")]
pub fn socket_path(owner: u32) -> Result<std::path::PathBuf, ExchangeError> {
    use std::os::unix::fs::MetadataExt;
    let runtime = std::path::PathBuf::from(format!("/run/user/{owner}"));
    let metadata = std::fs::symlink_metadata(&runtime).map_err(|error| {
        ExchangeError::Unavailable(format!("Mail owner runtime is unavailable: {error}"))
    })?;
    if !metadata.is_dir() || metadata.uid() != owner || metadata.mode() & 0o077 != 0 {
        return Err(ExchangeError::Unavailable(
            "Mail owner runtime must be a private owner directory".into(),
        ));
    }
    Ok(runtime.join(crate::SOCKET_NAME))
}

#[cfg(target_os = "linux")]
pub async fn connect(
    path: &Path,
    owner: u32,
) -> Result<Option<tokio::net::UnixStream>, ExchangeError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ExchangeError::Unavailable(format!(
                "Thunderbird mailbox socket is unavailable: {error}"
            )))
        }
    };
    if !metadata.file_type().is_socket() || metadata.uid() != owner || metadata.mode() & 0o077 != 0
    {
        return Err(ExchangeError::Unavailable(
            "Thunderbird mailbox socket must be private and owner-owned".into(),
        ));
    }
    let stream = match tokio::net::UnixStream::connect(path).await {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None)
        }
        Err(error) => {
            return Err(ExchangeError::Unavailable(format!(
                "connect Thunderbird mailbox bridge: {error}"
            )))
        }
    };
    let peer = stream
        .peer_cred()
        .map_err(|_| ExchangeError::Unavailable("Mail peer credentials unavailable".into()))?;
    let pid = peer
        .pid()
        .and_then(|pid| u32::try_from(pid).ok())
        .ok_or_else(|| ExchangeError::Unavailable("Mail peer pid unavailable".into()))?;
    if peer.uid() != owner {
        return Err(ExchangeError::Unavailable(
            "Mail bridge belongs to another owner".into(),
        ));
    }
    crate::validate_native_mail_launcher(pid).map_err(ExchangeError::Unavailable)?;
    Ok(Some(stream))
}

#[cfg(target_os = "linux")]
pub async fn dispatch<StartFut>(
    request: &MailRequest,
    owner: u32,
    deadline: u64,
    start_thunderbird: impl FnOnce() -> StartFut,
    ensure_session_current: impl Fn() -> Result<(), String>,
    ensure_package_current: impl Fn() -> Result<(), String>,
) -> Result<ExchangeOutput, ExchangeError>
where
    StartFut: std::future::Future<Output = Result<(), String>>,
{
    use serde_json::json;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let path = socket_path(owner)?;
    let mut stream = match connect(&path, owner).await? {
        Some(stream) => stream,
        None => {
            let remaining = Duration::from_millis(deadline.saturating_sub(now_ms()?));
            if remaining.is_zero() {
                return Err(ExchangeError::Unavailable(
                    "Mail request expired before startup".into(),
                ));
            }
            tokio::time::timeout(remaining, start_thunderbird())
                .await
                .map_err(|_| {
                    ExchangeError::Unavailable(
                        "Thunderbird mailbox startup deadline elapsed".into(),
                    )
                })?
                .map_err(ExchangeError::Unavailable)?;
            loop {
                if now_ms()? >= deadline {
                    return Err(ExchangeError::Unavailable(
                        "Thunderbird mailbox startup deadline elapsed".into(),
                    ));
                }
                ensure_session_current().map_err(ExchangeError::Authorization)?;
                if let Some(stream) = connect(&path, owner).await? {
                    break stream;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let mut args = request.args.clone();
    let output = args.remove("output");
    if let Some(account) = request.account.as_ref() {
        args.insert("account".into(), json!(account.as_str()));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let payload = serde_json::to_vec(&json!({
        "version": MAIL_PROTOCOL_VERSION,
        "id": id,
        "verb": request.action.as_str(),
        "args": args,
    }))
    .map_err(|error| ExchangeError::Execution(error.to_string()))?;
    if payload.len() > 1024 * 1024 {
        return Err(ExchangeError::Execution(
            "Mail request exceeds its frame limit".into(),
        ));
    }
    ensure_package_current().map_err(ExchangeError::Authorization)?;
    let duration = Duration::from_millis(deadline.saturating_sub(now_ms()?).min(35_000));
    if duration.is_zero() {
        return Err(ExchangeError::Unavailable(
            "Mail request expired before dispatch".into(),
        ));
    }
    let body = tokio::time::timeout(duration, async {
        stream
            .write_all(&(payload.len() as u32).to_le_bytes())
            .await?;
        stream.write_all(&payload).await?;
        let mut header = [0; 4];
        stream.read_exact(&mut header).await?;
        let length = u32::from_le_bytes(header) as usize;
        if length == 0 || length > crate::MAX_MAIL_FRAME {
            return Err(std::io::Error::other(
                "Mail response frame exceeds its limit",
            ));
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await?;
        Ok::<_, std::io::Error>(body)
    })
    .await
    .map_err(|_| ExchangeError::Indeterminate("Thunderbird Mail response deadline elapsed".into()))
    .and_then(|result| {
        result.map_err(|error| {
            ExchangeError::Indeterminate(format!("Mail exchange failed: {error}"))
        })
    })?;
    let response: BridgeResponse = serde_json::from_slice(&body).map_err(|_| {
        ExchangeError::Indeterminate("Thunderbird Mail returned an invalid envelope".into())
    })?;
    if response.version != MAIL_PROTOCOL_VERSION || response.id != id {
        return Err(ExchangeError::Indeterminate(
            "Thunderbird Mail response did not correlate".into(),
        ));
    }
    let mut result = match (response.ok, response.result, response.error) {
        (true, Some(result), None) if result.is_object() && response.dispatched => result,
        (false, None, Some(error)) if !error.is_empty() && error.len() <= 4096 => {
            return Err(if response.dispatched {
                ExchangeError::Indeterminate(error)
            } else {
                ExchangeError::Unavailable(error)
            });
        }
        _ => {
            return Err(ExchangeError::Indeterminate(
                "Thunderbird Mail returned an invalid result".into(),
            ))
        }
    };
    ensure_package_current().map_err(|_| {
        ExchangeError::Indeterminate("Mail call ended after dispatch to Thunderbird".into())
    })?;
    if request
        .account
        .as_ref()
        .is_some_and(|account| result["account"].as_str() != Some(account.as_str()))
    {
        return Err(ExchangeError::Indeterminate(
            "Thunderbird returned a different Mail account".into(),
        ));
    }
    let attachment = if request.action.as_str() == "attachment_download" {
        let limit = request.args["max_bytes"].as_u64().unwrap();
        let output_path = output
            .as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| ExchangeError::Execution("Mail attachment output is missing".into()))?
            .to_string();
        decode_attachment(&mut result, output_path, limit)?
    } else {
        None
    };
    Ok(ExchangeOutput { result, attachment })
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/exchange.rs"
    ));
}
