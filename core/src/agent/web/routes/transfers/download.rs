//! Download revisions are process-local. Only completed, stable hashes authorize reads.
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{rejection::QueryRejection, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{watch, Semaphore};

use super::{shareable, ApiError, MAX_CHUNK};

const WAIT: Duration = Duration::from_secs(5);
const MAX_SIZE: u64 = (1 << 53) - 1;
const CAPACITY: usize = 64;
static DOWNLOADS: LazyLock<Arc<Downloads>> = LazyLock::new(|| Arc::new(Downloads::default()));

fn error(status: StatusCode, code: &str, message: &str) -> ApiError {
    (status, Json(json!({"code": code, "error": message})))
}

fn invalid() -> ApiError {
    error(StatusCode::BAD_REQUEST, "invalid_request", "Invalid download query")
}

fn changed() -> ApiError {
    error(StatusCode::CONFLICT, "file_changed", "File changed; request its digest again")
}

fn upgrade() -> ApiError {
    error(StatusCode::UPGRADE_REQUIRED, "version_mismatch", "请更新手机上的 Yu")
}

fn failed() -> ApiError {
    error(StatusCode::INTERNAL_SERVER_ERROR, "download_failed", "Cannot read file")
}

fn visible(raw: &str) -> Result<PathBuf, ApiError> {
    shareable(raw).map_err(|(status, mut body)| {
        body["code"] = json!("file_unavailable");
        (status, body)
    })
}

#[derive(Deserialize)]
pub struct DownloadQuery {
    #[serde(default)]
    path: String,
    digest: Option<String>,
    sha256: Option<String>,
    offset: Option<u64>,
    length: Option<u64>,
}

type Request = Result<Query<DownloadQuery>, QueryRejection>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Revision {
    path: PathBuf,
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn check_size(size: u64) -> Result<u64, ApiError> {
    if size > MAX_SIZE {
        return Err(error(StatusCode::BAD_REQUEST, "file_too_large", "File too large"));
    }
    Ok(size)
}

impl Revision {
    fn open(path: &Path) -> Result<(File, Self), ApiError> {
        let file = File::options().read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path).map_err(|_| changed())?;
        let key = Self::inspect(&file, path)?;
        Ok((file, key))
    }

    fn inspect(file: &File, path: &Path) -> Result<Self, ApiError> {
        // Reject redirected ancestors and replaced or unlinked descriptors.
        let actual = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .map_err(|_| changed())?;
        let m = file.metadata().map_err(|_| changed())?;
        if actual != path || !m.is_file() {
            return Err(changed());
        }
        Ok(Self {
            path: path.to_owned(), dev: m.dev(), ino: m.ino(), size: check_size(m.len())?,
            mtime: (m.mtime(), m.mtime_nsec()), ctime: (m.ctime(), m.ctime_nsec()),
        })
    }

    fn ready(&self, digest: &str) -> Value {
        json!({"state": "ready", "name": self.path.file_name().unwrap().to_string_lossy(),
            "path": self.path.to_string_lossy(), "modified": u64::try_from(self.mtime.0).ok(),
            "size": self.size, "sha256": digest})
    }
}

#[derive(Clone)]
enum Status {
    Hashing { size: u64, hashed: u64 },
    Done(Result<Value, ApiError>),
}

#[derive(Default)]
struct Cache {
    ready: VecDeque<(Revision, String)>,
    running: HashMap<PathBuf, watch::Receiver<Status>>,
}

impl Cache {
    fn digest(&self, key: &Revision) -> Option<&str> {
        self.ready.iter().find(|(k, _)| k == key).map(|(_, d)| d.as_str())
    }

    fn insert(&mut self, key: Revision, digest: String) {
        self.ready.retain(|(old, _)| old.path != key.path);
        if self.ready.len() == CAPACITY {
            self.ready.pop_front();
        }
        self.ready.push_back((key, digest));
    }
}

struct Downloads {
    cache: Mutex<Cache>,
    slots: Arc<Semaphore>,
}

impl Default for Downloads {
    fn default() -> Self {
        Self { cache: Mutex::default(), slots: Arc::new(Semaphore::new(2)) }
    }
}

impl Downloads {
    fn start(self: &Arc<Self>, key: Revision) -> Result<watch::Receiver<Status>, ApiError> {
        self.start_with(key, || {})
    }

    fn start_with(self: &Arc<Self>, key: Revision, after_read: impl FnMut() + Send + 'static)
        -> Result<watch::Receiver<Status>, ApiError> {
        let mut cache = self.cache.lock().unwrap();
        if let Some(digest) = cache.digest(&key) {
            return Ok(watch::channel(Status::Done(Ok(key.ready(digest)))).1);
        }
        if let Some(rx) = cache.running.get(&key.path).cloned() {
            // Retire a background failure once a poll can observe it.
            if rx.has_changed().is_err() {
                cache.running.remove(&key.path);
            }
            return Ok(rx);
        }
        // Bound queued work independently of the completed digest cache.
        if cache.running.len() >= CAPACITY {
            cache.running.retain(|_, rx| rx.has_changed().is_ok());
            if cache.running.len() >= CAPACITY {
                return Err(error(StatusCode::SERVICE_UNAVAILABLE, "busy", "Too many downloads"));
            }
        }
        let (tx, rx) = watch::channel(Status::Hashing {size: key.size, hashed: 0});
        cache.running.insert(key.path.clone(), rx.clone());
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let permit = this.slots.clone().acquire_owned().await.unwrap();
            let path = key.path;
            let source = path.clone();
            let progress = tx.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                hash(&source, &progress, after_read)
            }).await.unwrap_or_else(|_| Err(failed()));
            let mut cache = this.cache.lock().unwrap();
            let done = result.map(|(key, digest)| {
                let response = key.ready(&digest);
                cache.insert(key, digest);
                response
            });
            if done.is_ok() || tx.receiver_count() > 1 {
                cache.running.remove(&path);
            }
            tx.send_replace(Status::Done(done));
            drop(tx);
        });
        Ok(rx)
    }
}

fn hash(path: &Path, progress: &watch::Sender<Status>, mut after_read: impl FnMut())
    -> Result<(Revision, String), ApiError> {
    let mut buffer = vec![0; 128 * 1024];
    for _ in 0..2 {
        let (file, key) = Revision::open(path)?;
        let size = key.size;
        let mut stream = file.take(size);
        let mut sha = Sha256::new();
        progress.send_replace(Status::Hashing {size, hashed: 0});
        while stream.limit() > 0 {
            let n = stream.read(&mut buffer).map_err(|_| failed())?;
            if n == 0 {
                break;
            }
            sha.update(&buffer[..n]);
            progress.send_replace(Status::Hashing {size, hashed: size - stream.limit()});
        }
        after_read();
        if stream.limit() == 0 && Revision::inspect(stream.get_ref(), path).is_ok_and(|after| after == key) {
            return Ok((key, hex::encode(sha.finalize())));
        }
    }
    Err(changed())
}

async fn response(mut rx: watch::Receiver<Status>) -> Result<Response, ApiError> {
    let _ = tokio::time::timeout(WAIT, rx.wait_for(|s| matches!(s, Status::Done(_)))).await;
    let status = rx.borrow().clone();
    match status {
        Status::Done(result) => Ok(Json(result?).into_response()),
        Status::Hashing { size, hashed } => Ok((StatusCode::ACCEPTED,
            Json(json!({"state": "hashing", "size": size, "hashed": hashed}))).into_response()),
    }
}

pub async fn file_stat(query: Request) -> Result<Response, ApiError> {
    let Query(q) = query.map_err(|_| invalid())?;
    if q.digest.as_deref() != Some("1") {
        return Err(upgrade());
    }
    let path = visible(&q.path)?;
    let (_, key) = Revision::open(&path)?;
    response(DOWNLOADS.start(key)?).await
}

fn read_range(downloads: &Downloads, path: &Path, offset: u64, length: u64, expected: &str,
    after_read: impl FnOnce()) -> Result<Vec<u8>, ApiError> {
    let (mut file, key) = Revision::open(path)?;
    if downloads.cache.lock().unwrap().digest(&key) != Some(expected) {
        return Err(changed());
    }
    if offset >= key.size {
        return Err(invalid());
    }
    let mut bytes = vec![0; length.min(key.size - offset) as usize];
    file.seek(SeekFrom::Start(offset)).map_err(|_| changed())?;
    file.read_exact(&mut bytes).map_err(|_| changed())?;
    after_read();
    if !Revision::inspect(&file, path).is_ok_and(|after| after == key) {
        return Err(changed());
    }
    Ok(bytes)
}

pub async fn file_read(query: Request) -> Result<Response, ApiError> {
    let Query(q) = query.map_err(|_| invalid())?;
    let expected = q.sha256.filter(|s| !s.is_empty()).ok_or_else(upgrade)?;
    let offset = q.offset.ok_or_else(invalid)?;
    let length = q.length.filter(|n| (1..=MAX_CHUNK as u64).contains(n)).ok_or_else(invalid)?;
    let path = visible(&q.path)?;
    let bytes = tokio::task::spawn_blocking(move || {
        read_range(&DOWNLOADS, &path, offset, length, &expected, || {})
    }).await.map_err(|_| failed())??;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/agent/web/routes/transfers/download.rs"));
}
