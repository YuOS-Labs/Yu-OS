//! Local Qwen3-ASR-1.7B speech-to-text via a resident `llama-server` process.
//!
//! Runs a single per-user `llama-server` bound to `$XDG_RUNTIME_DIR/yuos-stt/stt.sock`
//! (managed by `yuos-stt.service`, or started detached on demand when systemd is
//! unavailable) so the 1.7B Q4_K_M model + Q8_0 audio encoder stay warm in RAM
//! across CLI, desktop voice upload, Agent, and App requests.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;

use super::stt::{SpeechToText, SttError, SttMode, SttRequest, SttResponse};

pub const MODEL_ID: &str = "qwen3-asr-1.7b";
pub const MODEL_NAME: &str = "Qwen3-ASR-1.7B";
pub const DEFAULT_MODEL_FILE: &str = "Qwen3-ASR-1.7B.Q4_K_M.gguf";
pub const DEFAULT_MMPROJ_FILE: &str = "Qwen3-ASR-1.7B.mmproj-Q8_0.gguf";

const SYSTEMD_UNIT: &str = "yuos-stt.service";
const CTX_SIZE: &str = "4096";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
// The published GGUF ships a generic ChatML template. llama.cpp switches to its
// Qwen3-ASR prompt (no "Transcribe audio to text" user text, which the model
// echoes on silence) only when the template source contains `<asr_text>`.
const QWEN3_ASR_CHAT_TEMPLATE: &str = "{#- Qwen3-ASR <asr_text> -#}{% for message in messages %}{{'<|im_start|>' + message['role'] + '\\n' + message['content'] + '<|im_end|>' + '\\n'}}{% endfor %}{% if add_generation_prompt %}{{ '<|im_start|>assistant\\n' }}{% endif %}";

pub struct LlamaStt {
    model_dir: PathBuf,
    model_name: String,
    request_timeout: Duration,
}

impl LlamaStt {
    pub fn new(model_dir: impl Into<PathBuf>) -> Self {
        Self {
            model_dir: model_dir.into(),
            model_name: MODEL_NAME.to_string(),
            request_timeout: REQUEST_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        if !timeout.is_zero() {
            self.request_timeout = timeout;
        }
        self
    }

    pub fn default_model_dir() -> PathBuf {
        let user = crate::model::paths::user_model_version_dir(MODEL_ID, "v1");
        let configured = crate::model::paths::model_version_dir(MODEL_ID, "v1");
        if !crate::paths::uses_shared_user_stores() {
            return configured;
        }
        if resolve_model_files(&user).is_ok() {
            return user;
        }
        if configured != user && resolve_model_files(&configured).is_ok() {
            return configured;
        }
        #[cfg(unix)]
        {
            let sys = PathBuf::from("/var/lib/yuos/models")
                .join(MODEL_ID)
                .join("v1");
            if resolve_model_files(&sys).is_ok() {
                return sys;
            }
        }
        user
    }
}

pub fn resolve_model_dir(cfg: &crate::config::SttConfig) -> PathBuf {
    if let Some(custom) = cfg.model_dir.as_ref() {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    LlamaStt::default_model_dir()
}

pub fn build_from_config(cfg: &crate::config::SttConfig) -> LlamaStt {
    let stt = LlamaStt::new(resolve_model_dir(cfg));
    if cfg.request_timeout > 0 {
        stt.with_timeout(Duration::from_secs(cfg.request_timeout))
    } else {
        stt
    }
}

/// Fast precheck of the `llama-cpp` server binary and local GGUF + mmproj files.
pub fn precheck(cfg: &crate::config::SttConfig) -> Result<(), String> {
    let dir = resolve_model_dir(cfg);
    resolve_model_files(&dir)?;
    if !crate::model::engines::llama_cpp::is_server_installed() {
        return Err(
            "llama-cpp engine (llama-server) is not installed; run `yu engine update llama-cpp`"
                .into(),
        );
    }
    Ok(())
}

fn resolve_model_files(dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    if !dir.is_dir() {
        return Err(format!(
            "model dir does not exist: {} (run `yu model download {MODEL_ID}`)",
            dir.display()
        ));
    }
    let default_model = dir.join(DEFAULT_MODEL_FILE);
    let default_mmproj = dir.join(DEFAULT_MMPROJ_FILE);
    if default_model.is_file() && default_mmproj.is_file() {
        return Ok((default_model, default_mmproj));
    }

    let mut ggufs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("read model dir {}: {e}", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("gguf"))
        .collect();
    ggufs.sort();

    let mmproj = ggufs
        .iter()
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("mmproj"))
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "{} is missing audio encoder ({DEFAULT_MMPROJ_FILE}); run `yu model download {MODEL_ID}`",
                dir.display()
            )
        })?;
    let model = ggufs
        .into_iter()
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.to_ascii_lowercase().contains("mmproj"))
        })
        .ok_or_else(|| {
            format!(
                "{} is missing model weights ({DEFAULT_MODEL_FILE}); run `yu model download {MODEL_ID}`",
                dir.display()
            )
        })?;

    Ok((model, mmproj))
}

#[cfg(unix)]
fn runtime_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;

    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() })));
    let dir = base.join("yuos-stt");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("create stt runtime dir {}: {e}", dir.display()))?;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

#[cfg(unix)]
pub fn socket_path() -> Result<PathBuf, String> {
    Ok(runtime_dir()?.join("stt.sock"))
}

#[cfg(unix)]
fn pid_path() -> Result<PathBuf, String> {
    Ok(runtime_dir()?.join("stt.pid"))
}

fn thread_count_arg() -> String {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .to_string()
}

fn available_vulkan_device(server_bin: &Path) -> Option<String> {
    let mut probe = std::process::Command::new(server_bin);
    probe
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(lib_dir) = server_bin.parent() {
        prepend_library_path(&mut probe, lib_dir);
    }
    let output = probe.output().ok()?;
    if !output.status.success() {
        return None;
    }
    available_vulkan_device_from_output(&String::from_utf8_lossy(&output.stdout))
}

fn available_vulkan_device_from_output(output: &str) -> Option<String> {
    output
        .lines()
        .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name))
        .find(|name| name.starts_with("Vulkan"))
        .map(str::to_string)
}

fn build_server_command(
    server_bin: &Path,
    model_file: &Path,
    mmproj_file: &Path,
    host_arg: &std::ffi::OsStr,
) -> std::process::Command {
    let threads = thread_count_arg();
    let mut cmd = std::process::Command::new(server_bin);
    cmd.arg("--model")
        .arg(model_file)
        .arg("--mmproj")
        .arg(mmproj_file)
        .arg("--host")
        .arg(host_arg)
        .arg("--ctx-size")
        .arg(CTX_SIZE)
        .arg("--parallel")
        .arg("1")
        .arg("--cache-ram")
        .arg("0")
        .arg("--no-cache-idle-slots")
        .arg("--threads")
        .arg(&threads)
        .arg("--threads-batch")
        .arg(&threads)
        .arg("--flash-attn")
        .arg("on")
        .arg("--no-webui")
        .arg("--log-disable")
        .arg("--chat-template")
        .arg(QWEN3_ASR_CHAT_TEMPLATE);

    if let Some(device) = available_vulkan_device(server_bin) {
        cmd.arg("--device")
            .arg(device)
            .arg("--n-gpu-layers")
            .arg("99");
    }

    if let Some(lib_dir) = server_bin.parent() {
        prepend_library_path(&mut cmd, lib_dir);
    }
    cmd
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/model/tasks/llama_stt.rs"
    ));
}

fn prepend_library_path(cmd: &mut std::process::Command, dir: &Path) {
    #[cfg(target_os = "linux")]
    const VAR: &str = "LD_LIBRARY_PATH";
    #[cfg(target_os = "macos")]
    const VAR: &str = "DYLD_LIBRARY_PATH";
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    const VAR: &str = "PATH";

    let mut paths = vec![dir.to_path_buf()];
    if let Some(existing) = std::env::var_os(VAR) {
        paths.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env(VAR, joined);
    }
}

/// Foreground entry point for `yuos-stt.service` (`yu model stt-serve`).
///
/// Exits cleanly with code 0 when local STT is not active or not downloaded so
/// systemd does not crash-loop on boot before the user enables local STT.
#[cfg(unix)]
pub fn serve() -> Result<serde_json::Value, String> {
    use std::os::unix::process::CommandExt;

    let user_cfg = crate::config::load_user_config();
    let cfg = &user_cfg.stt;
    if !matches!(cfg.provider.as_str(), "local" | "qwen3-local") {
        eprintln!("yuos-stt: stt.provider is not local; exiting cleanly");
        return Ok(serde_json::json!({"status": "disabled"}));
    }
    let dir = resolve_model_dir(cfg);
    let (model_file, mmproj_file) = match resolve_model_files(&dir) {
        Ok(files) => files,
        Err(err) => {
            eprintln!("yuos-stt: {err}; exiting cleanly");
            return Ok(serde_json::json!({"status": "not_installed"}));
        }
    };
    let Some(server_bin) = crate::engine_pkg::active_binary_path("llama-cpp", "llama-server")
    else {
        eprintln!("yuos-stt: llama-server is not installed; exiting cleanly");
        return Ok(serde_json::json!({"status": "engine_missing"}));
    };

    let sock = socket_path()?;
    let _ = std::fs::remove_file(&sock);

    let mut cmd = build_server_command(&server_bin, &model_file, &mmproj_file, sock.as_os_str());
    cmd.stdin(Stdio::null());
    let err = cmd.exec();
    Err(format!("exec llama-server: {err}"))
}

#[cfg(not(unix))]
pub fn serve() -> Result<serde_json::Value, String> {
    Err("resident stt-serve is only supported on Unix".into())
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
fn try_systemctl_user(args: &[&str]) -> bool {
    if !has_user_systemd() {
        return false;
    }
    std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn spawn_detached_server(model_dir: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let (model_file, mmproj_file) = resolve_model_files(model_dir)?;
    let server_bin = crate::engine_pkg::active_binary_path("llama-cpp", "llama-server")
        .ok_or_else(|| {
            "llama-cpp engine (llama-server) is not installed; run `yu engine update llama-cpp`"
                .to_string()
        })?;
    let sock = socket_path()?;
    let _ = std::fs::remove_file(&sock);

    let mut cmd = build_server_command(&server_bin, &model_file, &mmproj_file, sock.as_os_str());
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("start resident llama-server: {e}"))?;
    if let Ok(path) = pid_path() {
        let _ = std::fs::write(path, child.id().to_string());
    }
    Ok(())
}

/// Start the unified local model broker in the background without blocking.
pub fn start_resident_background(cfg: &crate::config::SttConfig) {
    #[cfg(unix)]
    {
        if precheck(cfg).is_err() {
            return;
        }
        let _ = try_systemctl_user(&["start", "--no-block", crate::model::ipc::SYSTEMD_UNIT]);
    }
    #[cfg(not(unix))]
    let _ = cfg;
}

/// Unload the local STT model from the broker (and stop any legacy unit) to
/// release RAM when disabled or switched away.
pub fn stop_resident() {
    #[cfg(unix)]
    {
        let model_id = format!("stt:{MODEL_ID}");
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                let _ = tokio::task::block_in_place(|| {
                    handle.block_on(crate::model::ipc::unload(&model_id))
                });
            }
            Err(_) => {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    let _ = rt.block_on(crate::model::ipc::unload(&model_id));
                }
            }
        }
        let _ = try_systemctl_user(&["stop", SYSTEMD_UNIT]);
        if let Ok(path) = pid_path() {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(pid) = raw.trim().parse::<i32>() {
                    let is_llama = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                        .map(|c| c.trim() == "llama-server")
                        .unwrap_or(false);
                    if is_llama {
                        unsafe {
                            libc::kill(pid, libc::SIGTERM);
                        }
                    }
                }
            }
            let _ = std::fs::remove_file(path);
        }
        if let Ok(sock) = socket_path() {
            let _ = std::fs::remove_file(sock);
        }
    }
}

#[cfg(unix)]
fn build_unix_client(sock: &Path, timeout: Duration) -> Result<reqwest::Client, SttError> {
    reqwest::Client::builder()
        .unix_socket(sock.to_path_buf())
        .no_proxy()
        .timeout(timeout)
        .build()
        .map_err(|e| SttError::Transport(format!("init stt http client: {e}")))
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
async fn ensure_resident_ready(
    model_dir: &Path,
    timeout: Duration,
) -> Result<reqwest::Client, SttError> {
    let sock = socket_path().map_err(SttError::Transport)?;
    let client = build_unix_client(&sock, timeout)?;
    if sock.exists() && is_healthy(&client).await {
        return Ok(client);
    }

    // Acquire a per-user lock while starting so concurrent requests don't double-spawn.
    let lock_path = runtime_dir()
        .map_err(SttError::Transport)?
        .join("stt.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| SttError::Transport(format!("open stt lock: {e}")))?;
    use std::os::unix::io::AsRawFd;
    unsafe {
        libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX);
    }

    let result = async {
        if sock.exists() && is_healthy(&client).await {
            return Ok(client.clone());
        }
        if !try_systemctl_user(&["start", "--no-block", SYSTEMD_UNIT]) {
            spawn_detached_server(model_dir).map_err(SttError::Transport)?;
        }
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if sock.exists() && is_healthy(&client).await {
                return Ok(client.clone());
            }
            if Instant::now() >= deadline {
                return Err(SttError::Transport(
                    "timed out waiting for local Qwen3-ASR server readiness".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    .await;

    unsafe {
        libc::flock(lock_file.as_raw_fd(), libc::LOCK_UN);
    }
    drop(lock_file);
    result
}

/// Probe whether the local STT model can be loaded via the unified broker.
pub async fn verify_resident(cfg: &crate::config::SttConfig) -> Result<(), String> {
    precheck(cfg)?;
    #[cfg(unix)]
    {
        if crate::model::ipc::should_use_broker() {
            let dir = resolve_model_dir(cfg);
            let (model_file, mmproj_file) = resolve_model_files(&dir)?;
            let spec = crate::model::broker::adapter::ModelSpec {
                id: format!("stt:{MODEL_ID}"),
                task: crate::model::registry::Task::Stt,
                engine: crate::model::broker::llama_adapter::ENGINE_NAME.into(),
                model_path: model_file,
                mmproj_path: Some(mmproj_file),
                ctx_size: 4096,
                idle_timeout_secs: 300,
            };
            crate::model::ipc::load(spec).await?;
            return Ok(());
        }
        let dir = resolve_model_dir(cfg);
        ensure_resident_ready(&dir, REQUEST_TIMEOUT)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// Strip Qwen3-ASR's `language <Name><asr_text>` prefix from raw llama-server output.
pub fn parse_qwen_asr_output(raw: &str) -> (Option<String>, String) {
    if let Some((prefix, text)) = raw.split_once("<asr_text>") {
        let lang = prefix
            .trim()
            .strip_prefix("language")
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
            .map(str::to_string);
        (lang, text.trim().to_string())
    } else {
        (None, raw.trim().to_string())
    }
}

#[derive(Debug, Deserialize)]
struct WireTranscription {
    text: String,
    #[serde(default)]
    language: Option<String>,
}

fn guess_mime(filename: &str) -> &'static str {
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "mp4" => "audio/mp4",
        "webm" => "audio/webm",
        _ => "application/octet-stream",
    }
}

#[async_trait]
impl SpeechToText for LlamaStt {
    fn name(&self) -> &str {
        "local"
    }

    fn model(&self) -> &str {
        &self.model_name
    }

    fn is_configured(&self) -> bool {
        resolve_model_files(&self.model_dir).is_ok()
            && crate::model::engines::llama_cpp::is_server_installed()
    }

    async fn transcribe(&self, request: SttRequest) -> Result<SttResponse, SttError> {
        if request.audio.is_empty() {
            return Err(SttError::InvalidInput(
                "audio bytes must not be empty".into(),
            ));
        }
        if request.mode == SttMode::Translate {
            return Err(SttError::InvalidInput(
                "local Qwen3-ASR supports transcription only, not translation".into(),
            ));
        }
        if !self.is_configured() {
            return Err(SttError::NotConfigured);
        }

        #[cfg(not(unix))]
        return Err(SttError::Transport(
            "local resident STT is only supported on Unix".into(),
        ));

        #[cfg(unix)]
        {
            if crate::model::ipc::should_use_broker() {
                use base64::Engine as _;
                use crate::model::broker::adapter::{
                    BrokerRequest, BrokerResponse, ModelSpec, Priority,
                };

                let (model_file, mmproj_file) =
                    resolve_model_files(&self.model_dir).map_err(SttError::Transport)?;
                let spec = ModelSpec {
                    id: format!("stt:{MODEL_ID}"),
                    task: crate::model::registry::Task::Stt,
                    engine: crate::model::broker::llama_adapter::ENGINE_NAME.into(),
                    model_path: model_file,
                    mmproj_path: Some(mmproj_file),
                    ctx_size: 4096,
                    idle_timeout_secs: 300,
                };
                let filename = if request.filename.trim().is_empty() {
                    "audio.wav".to_string()
                } else {
                    request.filename
                };
                let resp = crate::model::ipc::infer(
                    spec,
                    Priority::Realtime,
                    BrokerRequest::Transcribe {
                        audio_base64: base64::engine::general_purpose::STANDARD
                            .encode(&request.audio),
                        filename,
                        language: request.language.filter(|l| !l.trim().is_empty()),
                    },
                    self.request_timeout,
                )
                .await
                .map_err(SttError::Transport)?;
                if let BrokerResponse::Transcribe {
                    text,
                    language,
                    raw,
                    ..
                } = resp
                {
                    return Ok(SttResponse {
                        text,
                        model: self.model_name.clone(),
                        language,
                        raw,
                    });
                }
                return Err(SttError::Parse("unexpected broker response for stt".into()));
            }

            let client = ensure_resident_ready(&self.model_dir, self.request_timeout).await?;
            let filename = if request.filename.trim().is_empty() {
                "audio.wav".to_string()
            } else {
                request.filename
            };
            let mime = guess_mime(&filename);
            let part = Part::bytes(request.audio)
                .file_name(filename)
                .mime_str(mime)
                .map_err(|e| SttError::Transport(e.to_string()))?;

            // llama-server only accepts `response_format=json` for transcription and
            // echoes `prompt` back verbatim on Qwen3-ASR (llama.cpp#33075), so omit prompt.
            let mut form = Form::new()
                .part("file", part)
                .text("model", MODEL_ID)
                .text("response_format", "json");
            if let Some(lang) = request.language.filter(|l| !l.trim().is_empty()) {
                form = form.text("language", lang);
            }

            let resp = client
                .post("http://localhost/v1/audio/transcriptions")
                .multipart(form)
                .send()
                .await
                .map_err(|e| SttError::Transport(format!("local stt request failed: {e}")))?;
            let status = resp.status();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| SttError::Transport(format!("read local stt reply: {e}")))?;
            if !status.is_success() {
                return Err(SttError::Provider {
                    status: status.as_u16(),
                    message: String::from_utf8_lossy(&bytes).chars().take(400).collect(),
                });
            }

            let raw: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|e| SttError::Parse(e.to_string()))?;
            let wire: WireTranscription =
                serde_json::from_value(raw.clone()).map_err(|e| SttError::Parse(e.to_string()))?;
            let (detected_lang, text) = parse_qwen_asr_output(&wire.text);
            let language = detected_lang.or(wire.language);

            Ok(SttResponse {
                text,
                model: self.model_name.clone(),
                language,
                raw,
            })
        }
    }
}
