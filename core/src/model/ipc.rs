//! Unix-socket HTTP client and wire types for the unified local Model Broker.
//!
//! All local model callers (STT, Embed, TTS, local LLM, CLI) talk to the
//! per-user broker at `$XDG_RUNTIME_DIR/yuos-model/broker.sock`. Cloud
//! providers never go through this layer.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::broker::adapter::{BrokerRequest, BrokerResponse, ModelSpec, Priority, StreamChunk};
use super::broker::{BrokerStatus, LoadedModelStatus};

pub const SYSTEMD_UNIT: &str = "yuos-model.service";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Serialize, Deserialize)]
pub struct InferEnvelope {
    pub spec: ModelSpec,
    #[serde(default)]
    pub priority: Priority,
    pub request: BrokerRequest,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UnloadEnvelope {
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UnloadReply {
    pub unloaded: bool,
}

#[derive(Debug, Deserialize)]
struct ErrorReply {
    error: String,
}

#[cfg(unix)]
pub fn runtime_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;

    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() })));
    let dir = base.join("yuos-model");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("create model broker runtime dir {}: {e}", dir.display()))?;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

#[cfg(unix)]
pub fn broker_socket_path() -> Result<PathBuf, String> {
    Ok(runtime_dir()?.join("broker.sock"))
}

#[cfg(unix)]
pub fn slots_dir() -> Result<PathBuf, String> {
    Ok(runtime_dir()?.join("slots"))
}

/// Whether the current process should route local inference to the shared
/// per-user broker daemon (disabled in isolated tests).
pub fn should_use_broker() -> bool {
    #[cfg(unix)]
    {
        !cfg!(test) && std::env::var_os("YUOS_CONFIG_PATH").is_none()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(unix)]
fn build_client(sock: &Path, timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .unix_socket(sock.to_path_buf())
        .no_proxy()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("init broker http client: {e}"))
}

#[cfg(unix)]
async fn is_healthy(client: &reqwest::Client) -> bool {
    client
        .get("http://localhost/health")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

#[cfg(unix)]
fn has_user_systemd() -> bool {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() })));
    base.join("systemd/private").exists()
}

#[cfg(unix)]
fn try_start_systemd_unit() -> bool {
    if !has_user_systemd() {
        return false;
    }
    std::process::Command::new("systemctl")
        .args(["--user", "start", "--no-block", SYSTEMD_UNIT])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn spawn_detached_broker() -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let exe = std::env::current_exe().map_err(|e| format!("resolve yu binary: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["model", "serve"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("spawn detached model broker: {e}"))
}

#[cfg(unix)]
async fn ensure_client(timeout: Duration) -> Result<reqwest::Client, String> {
    let sock = broker_socket_path()?;
    let client = build_client(&sock, timeout)?;
    if sock.exists() && is_healthy(&client).await {
        return Ok(client);
    }

    let lock_path = runtime_dir()?.join("broker.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("open broker lock: {e}"))?;
    use std::os::unix::io::AsRawFd;
    unsafe {
        libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX);
    }

    let result = async {
        if sock.exists() && is_healthy(&client).await {
            return Ok(client.clone());
        }
        if !try_start_systemd_unit() {
            spawn_detached_broker()?;
        }
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if sock.exists() && is_healthy(&client).await {
                return Ok(client.clone());
            }
            if Instant::now() >= deadline {
                return Err("timed out waiting for local model broker readiness".into());
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }
    .await;

    unsafe {
        libc::flock(lock_file.as_raw_fd(), libc::LOCK_UN);
    }
    drop(lock_file);
    result
}

/// Send an inference request through the unified local Model Broker, starting
/// the broker on demand if it is not yet running.
#[cfg(unix)]
pub async fn infer(
    spec: ModelSpec,
    priority: Priority,
    request: BrokerRequest,
    timeout: Duration,
) -> Result<BrokerResponse, String> {
    let timeout = if timeout.is_zero() {
        DEFAULT_REQUEST_TIMEOUT
    } else {
        timeout
    };
    let client = ensure_client(timeout).await?;
    post_infer(&client, &InferEnvelope { spec, priority, request }).await
}

/// Non-starting fast path for latency-sensitive pre-routing calls: returns
/// `None` immediately when the broker socket is absent, and logs a failed call.
#[cfg(unix)]
pub async fn try_infer_if_running(
    spec: ModelSpec,
    priority: Priority,
    request: BrokerRequest,
    timeout: Duration,
) -> Option<BrokerResponse> {
    let sock = broker_socket_path().ok()?;
    if !sock.exists() {
        return None;
    }
    let client = build_client(&sock, timeout).ok()?;
    post_infer(&client, &InferEnvelope { spec, priority, request })
        .await
        .inspect_err(|error| tracing::warn!(%error, "local model skipped"))
        .ok()
}

#[cfg(unix)]
async fn post_infer(
    client: &reqwest::Client,
    envelope: &InferEnvelope,
) -> Result<BrokerResponse, String> {
    let resp = client
        .post("http://localhost/v1/infer")
        .json(envelope)
        .send()
        .await
        .map_err(|e| format!("model broker request failed: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read model broker reply: {e}"))?;
    if !status.is_success() {
        if let Ok(err) = serde_json::from_slice::<ErrorReply>(&bytes) {
            return Err(err.error);
        }
        return Err(format!(
            "model broker HTTP {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&bytes)
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("parse model broker reply: {e}"))
}

/// Stream incremental chat chunks from `/v1/infer/stream`.
#[cfg(unix)]
pub async fn infer_stream(
    spec: ModelSpec,
    priority: Priority,
    request: BrokerRequest,
    timeout: Duration,
) -> Result<futures_util::stream::BoxStream<'static, Result<StreamChunk, String>>, String> {
    use futures_util::StreamExt;

    let timeout = if timeout.is_zero() {
        DEFAULT_REQUEST_TIMEOUT
    } else {
        timeout
    };
    let client = ensure_client(timeout).await?;
    let resp = client
        .post("http://localhost/v1/infer/stream")
        .json(&InferEnvelope {
            spec,
            priority,
            request,
        })
        .send()
        .await
        .map_err(|e| format!("model broker stream failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let bytes = resp.bytes().await.unwrap_or_default();
        if let Ok(err) = serde_json::from_slice::<ErrorReply>(&bytes) {
            return Err(err.error);
        }
        return Err(format!(
            "model broker stream HTTP {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&bytes)
        ));
    }

    let (tx, rx) = tokio::sync::mpsc::channel(32);
    let mut bytes_stream = resp.bytes_stream();
    tokio::spawn(async move {
        let mut buf = String::new();
        while let Some(item) = bytes_stream.next().await {
            let bytes = match item {
                Ok(b) => b,
                Err(e) => {
                    let _ = tx.send(Err(format!("read broker stream: {e}"))).await;
                    return;
                }
            };
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(nl) = buf.find('\n') {
                let line = buf[..nl].trim().to_string();
                buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data.is_empty() {
                    continue;
                }
                let parsed = serde_json::from_str::<StreamChunk>(data)
                    .map_err(|e| format!("parse broker stream chunk: {e}"));
                if tx.send(parsed).await.is_err() {
                    return;
                }
            }
        }
    });

    let out = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Ok(out.boxed())
}

#[cfg(unix)]
pub async fn load(spec: ModelSpec) -> Result<LoadedModelStatus, String> {
    let client = ensure_client(DEFAULT_REQUEST_TIMEOUT).await?;
    let resp = client
        .post("http://localhost/v1/load")
        .json(&spec)
        .send()
        .await
        .map_err(|e| format!("model broker load failed: {e}"))?;
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        if let Ok(err) = serde_json::from_slice::<ErrorReply>(&bytes) {
            return Err(err.error);
        }
        return Err(format!(
            "model broker load HTTP {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&bytes)
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("parse load reply: {e}"))
}

#[cfg(unix)]
pub async fn unload(id: &str) -> Result<bool, String> {
    let sock = broker_socket_path()?;
    if !sock.exists() {
        return Ok(false);
    }
    let client = build_client(&sock, Duration::from_secs(15))?;
    let resp = client
        .post("http://localhost/v1/unload")
        .json(&UnloadEnvelope { id: id.to_string() })
        .send()
        .await
        .map_err(|e| format!("model broker unload failed: {e}"))?;
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        if let Ok(err) = serde_json::from_slice::<ErrorReply>(&bytes) {
            return Err(err.error);
        }
        return Err(format!(
            "model broker unload HTTP {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&bytes)
        ));
    }
    let reply: UnloadReply =
        serde_json::from_slice(&bytes).map_err(|e| format!("parse unload reply: {e}"))?;
    Ok(reply.unloaded)
}

/// Query broker status if running (does not start the broker on read-only status checks).
#[cfg(unix)]
pub async fn status_if_running() -> Option<BrokerStatus> {
    let sock = broker_socket_path().ok()?;
    if !sock.exists() {
        return None;
    }
    let client = build_client(&sock, Duration::from_secs(2)).ok()?;
    let resp = client.get("http://localhost/v1/status").send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<BrokerStatus>().await.ok()
}

