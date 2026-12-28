//! Phone file transfers over any authenticated transport (LAN or Yu cloud).
//!
//! Uploads are resumable: each chunk appends at the offset the computer
//! reports, and the last chunk moves the file to `~/Downloads` under a fresh
//! name. Downloads read byte ranges of one visible file in the owner's home.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::agent::safety::file_safety::{classify, SafetyCategory};

/// Largest upload chunk or download range.
pub const MAX_CHUNK: usize = 2 * 1024 * 1024;
/// Unfinished uploads are kept this long for a resume.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

type ApiError = (StatusCode, Json<Value>);

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Serialize, Deserialize)]
struct Upload {
    name: String,
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

#[derive(Deserialize)]
pub struct NewUpload {
    name: String,
    size: u64,
}

#[derive(Deserialize)]
pub struct Offset {
    offset: u64,
}

#[derive(Deserialize)]
pub struct FileRange {
    path: String,
    #[serde(default)]
    offset: u64,
    length: Option<u64>,
}

fn failure(status: StatusCode, message: impl Into<String>) -> ApiError {
    (status, Json(json!({ "error": message.into() })))
}

fn io(error: std::io::Error) -> ApiError {
    failure(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

fn home() -> PathBuf {
    PathBuf::from(crate::paths::effective_home())
}

fn staging() -> PathBuf {
    crate::paths::user_data_dir().join("transfers")
}

/// `POST /api/transfers/uploads` — `{name, size}` → `{id, offset}`.
pub async fn create_upload(Json(body): Json<NewUpload>) -> Result<Json<Value>, ApiError> {
    let name = clean_name(&body.name)
        .ok_or_else(|| failure(StatusCode::BAD_REQUEST, "invalid file name"))?;
    let _guard = LOCK.lock().await;
    let dir = staging();
    std::fs::create_dir_all(&dir).map_err(io)?;
    prune(&dir);
    let mut bytes = [0_u8; 16];
    crate::credential::os_random_bytes(&mut bytes)
        .map_err(|error| failure(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let id = hex::encode(bytes);
    std::fs::File::create(dir.join(format!("{id}.part"))).map_err(io)?;
    save(&id, &Upload { name, size: body.size, path: None })?;
    Ok(Json(json!({ "id": id, "offset": 0 })))
}

/// `GET /api/transfers/uploads/{id}` — `{offset, size, path?}`; resume at `offset`.
pub async fn upload_status(UrlPath(id): UrlPath<String>) -> Result<Json<Value>, ApiError> {
    let _guard = LOCK.lock().await;
    let upload = load(&id)?;
    status(&id, &upload).map(Json)
}

/// `PUT /api/transfers/uploads/{id}?offset=N` — appends the body at `N`.
/// The last chunk moves the file to `~/Downloads` and returns its `path`.
pub async fn put_chunk(
    UrlPath(id): UrlPath<String>,
    Query(query): Query<Offset>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let _guard = LOCK.lock().await;
    let mut upload = load(&id)?;
    let current = status(&id, &upload)?;
    if upload.path.is_some() {
        return Ok(Json(current));
    }
    let offset = current["offset"].as_u64().unwrap_or_default();
    if query.offset != offset {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({ "error": "offset mismatch", "offset": offset })),
        ));
    }
    let end = offset + body.len() as u64;
    if end > upload.size {
        return Err(failure(StatusCode::BAD_REQUEST, "chunk exceeds the declared size"));
    }
    let part = staging().join(format!("{id}.part"));
    let mut file = tokio::fs::OpenOptions::new()
        .append(true)
        .open(&part)
        .await
        .map_err(io)?;
    file.write_all(&body).await.map_err(io)?;
    if end < upload.size {
        return Ok(Json(json!({ "offset": end, "size": upload.size })));
    }
    file.sync_all().await.map_err(io)?;
    let downloads = home().join("Downloads");
    std::fs::create_dir_all(&downloads).map_err(io)?;
    let dest = unique(&downloads, &upload.name);
    std::fs::rename(&part, &dest).map_err(io)?;
    upload.path = Some(dest.to_string_lossy().into_owned());
    save(&id, &upload)?;
    status(&id, &upload).map(Json)
}

/// `GET /api/transfers/file/stat?path=` — `{name, size, modified}` of a file the phone may download.
pub async fn file_stat(Query(query): Query<FileRange>) -> Result<Json<Value>, ApiError> {
    let path = shareable(&query.path)?;
    let meta = std::fs::metadata(&path).map_err(io)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|age| age.as_secs());
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
    Ok(Json(json!({ "name": name, "size": meta.len(), "modified": modified, "path": path })))
}

/// `GET /api/transfers/file?path=&offset=&length=` — raw bytes of that range.
pub async fn file_read(Query(query): Query<FileRange>) -> Result<Response, ApiError> {
    let path = shareable(&query.path)?;
    let length = query.length.unwrap_or(MAX_CHUNK as u64).min(MAX_CHUNK as u64);
    let mut file = tokio::fs::File::open(&path).await.map_err(io)?;
    file.seek(std::io::SeekFrom::Start(query.offset))
        .await
        .map_err(io)?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes).await.map_err(io)?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

/// Only visible files in the owner's home: no hidden component (dot
/// directories hold credentials and Yu OS's own keys) and no credential file.
fn shareable(raw: &str) -> Result<PathBuf, ApiError> {
    let denied = || {
        failure(
            StatusCode::FORBIDDEN,
            "Only visible files in your home folder can be sent to the phone",
        )
    };
    if !Path::new(raw).is_absolute() {
        return Err(failure(StatusCode::BAD_REQUEST, "the path must be absolute"));
    }
    let path = std::fs::canonicalize(raw)
        .map_err(|_| failure(StatusCode::NOT_FOUND, format!("{raw} does not exist")))?;
    let home = std::fs::canonicalize(home()).map_err(io)?;
    let inside = path.strip_prefix(&home).map_err(|_| denied())?;
    let hidden = inside.components().any(
        |part| matches!(part, Component::Normal(name) if name.to_string_lossy().starts_with('.')),
    );
    if hidden || classify(&path).category() == Some(SafetyCategory::Credential) {
        return Err(denied());
    }
    if !path.is_file() {
        return Err(failure(StatusCode::BAD_REQUEST, format!("{raw} is not a file")));
    }
    Ok(path)
}

fn clean_name(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next()?;
    let name: String = base.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    (!name.is_empty() && name != "." && name != ".." && name.len() <= 255)
        .then(|| name.to_string())
}

fn unique(dir: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| path.symlink_metadata().is_ok();
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|path| !taken(path))
        .unwrap_or(first)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn load(id: &str) -> Result<Upload, ApiError> {
    let expired = || failure(StatusCode::NOT_FOUND, "This upload expired; send the file again");
    if !valid_id(id) {
        return Err(expired());
    }
    let text = std::fs::read(staging().join(format!("{id}.json"))).map_err(|_| expired())?;
    serde_json::from_slice(&text).map_err(|_| expired())
}

fn save(id: &str, upload: &Upload) -> Result<(), ApiError> {
    let text = serde_json::to_vec(upload)
        .map_err(|error| failure(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    std::fs::write(staging().join(format!("{id}.json")), text).map_err(io)
}

fn status(id: &str, upload: &Upload) -> Result<Value, ApiError> {
    if let Some(path) = &upload.path {
        return Ok(json!({ "offset": upload.size, "size": upload.size, "path": path }));
    }
    let offset = std::fs::metadata(staging().join(format!("{id}.part")))
        .map_err(io)?
        .len();
    Ok(json!({ "offset": offset, "size": upload.size }))
}

fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age > KEEP);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/web/routes/transfers.rs"
    ));
}
