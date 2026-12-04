//! `POST /api/voice/upload` — transcribe a recorded audio blob.

use std::{
    env,
    ffi::{OsStr, OsString},
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::{self, Read as _},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Bytes,
    extract::{State, rejection::BytesRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use yuos_agent_protocol::{ErrorCode, ErrorEnvelope, VoiceResponse};
use serde::Deserialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::Command,
    sync::Mutex,
    time::timeout,
};

use crate::state::AppState;

const DEFAULT_YUOS_BIN: &str = "/usr/local/bin/yu";
const TRANSCRIPTION_TIMEOUT: Duration = Duration::from_secs(120);
const STDOUT_LIMIT: usize = 1024 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;
const TEMP_FILE_ATTEMPTS: usize = 16;

#[derive(Debug)]
pub(crate) enum VoiceApiError {
    InvalidBody,
    EmptyBody,
    PayloadTooLarge,
    UnsupportedMediaType,
    RuntimeUnavailable,
    BackendUnavailable,
    BackendTimeout,
    BackendFailed,
    InvalidBackendResponse,
    CleanupFailed,
}

impl IntoResponse for VoiceApiError {
    fn into_response(self) -> Response {
        let (status, code, error, hint) = match self {
            Self::InvalidBody => (
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
                "invalid audio body",
                None,
            ),
            Self::EmptyBody => (
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
                "audio body is empty",
                None,
            ),
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                ErrorCode::PayloadTooLarge,
                "audio body exceeds 25 MiB",
                Some("Keep recordings under two minutes."),
            ),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                ErrorCode::UnsupportedMediaType,
                "unsupported audio media type",
                Some("Record or upload WAV, MP3, M4A, FLAC, OGG, or WebM audio."),
            ),
            Self::RuntimeUnavailable => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                "voice upload storage is unavailable",
                Some("Restart yuos-agent-bridge.service and try again."),
            ),
            Self::BackendUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::ServiceUnavailable,
                "voice transcription service is unavailable",
                Some("Configure speech-to-text in Agent settings."),
            ),
            Self::BackendTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                ErrorCode::Timeout,
                "voice transcription timed out",
                Some("Try a shorter recording."),
            ),
            Self::BackendFailed => (
                StatusCode::BAD_GATEWAY,
                ErrorCode::UpstreamError,
                "voice transcription failed",
                Some("Configure speech-to-text in Agent settings or retry."),
            ),
            Self::InvalidBackendResponse => (
                StatusCode::BAD_GATEWAY,
                ErrorCode::UpstreamError,
                "invalid response from voice transcription service",
                Some("Check the configured speech-to-text provider."),
            ),
            Self::CleanupFailed => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::Internal,
                "failed to clean up voice upload",
                Some("Restart yuos-agent-bridge.service and try again."),
            ),
        };
        let mut envelope = ErrorEnvelope::new(code, error);
        if let Some(hint) = hint {
            envelope = envelope.with_hint(hint);
        }
        (status, Json(envelope)).into_response()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ValidationError {
    EmptyBody,
    PayloadTooLarge,
    UnsupportedMediaType,
}

#[derive(Debug, PartialEq, Eq)]
struct AudioFormat {
    mime_type: String,
    extension: &'static str,
}

#[derive(Debug)]
enum TranscriptionError {
    Spawn(io::Error),
    Communicate(io::Error),
    Timeout,
    StdoutTooLarge,
    ExitFailure {
        code: Option<i32>,
        stderr_bytes: usize,
        stderr_truncated: bool,
    },
    InvalidResponse(TranscriptParseError),
}

#[derive(Debug, PartialEq, Eq)]
enum TranscriptParseError {
    InvalidJson,
    MissingText,
}

struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

struct TempAudio {
    path: PathBuf,
    cleaned: bool,
}

impl TempAudio {
    fn path(&self) -> &Path {
        &self.path
    }

    fn cleanup(mut self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => {
                self.cleaned = true;
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.cleaned = true;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for TempAudio {
    fn drop(&mut self) {
        if !self.cleaned {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub async fn warmup(State(_state): State<AppState>) -> StatusCode {
    if resolve_local_stt_paths().is_some() {
        tokio::spawn(async {
            // A real inference pages the GPU weights back in while the user is still speaking;
            // the driver evicts them after ~1 minute idle, which otherwise stalls the first result.
            if local_stt_lock().try_lock().is_err() {
                return;
            }
            let format = AudioFormat {
                mime_type: "audio/wav".into(),
                extension: "wav",
            };
            if let Err(error) = transcribe_local_resident(&silent_wav(), &format).await {
                tracing::warn!(%error, "local STT warmup failed");
            }
        });
    }
    StatusCode::ACCEPTED
}

fn silent_wav() -> Vec<u8> {
    const SAMPLES: u32 = 8_000;
    let data_len = SAMPLES * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(44 + data_len as usize, 0);
    wav
}

pub async fn upload(
    State(_state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<VoiceResponse>, VoiceApiError> {
    let body = match body {
        Ok(body) => body,
        Err(rejection) => {
            let status = rejection.into_response().status();
            return Err(if status == StatusCode::PAYLOAD_TOO_LARGE {
                VoiceApiError::PayloadTooLarge
            } else {
                VoiceApiError::InvalidBody
            });
        }
    };
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let format = validate_upload(body.len(), content_type).map_err(|error| match error {
        ValidationError::EmptyBody => VoiceApiError::EmptyBody,
        ValidationError::PayloadTooLarge => VoiceApiError::PayloadTooLarge,
        ValidationError::UnsupportedMediaType => VoiceApiError::UnsupportedMediaType,
    })?;

    let has_custom_yu_bin = env::var_os("YUOS_BIN")
        .filter(|value| !value.is_empty() && value != OsStr::new(DEFAULT_YUOS_BIN))
        .is_some();
    if !has_custom_yu_bin && resolve_local_stt_paths().is_some() {
        let text = transcribe_local_resident(&body, &format)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "local resident STT transcription failed");
                VoiceApiError::BackendFailed
            })?;
        return Ok(Json(VoiceResponse {
            text,
            bytes_received: body.len(),
            mime_type: format.mime_type,
            placeholder: false,
        }));
    }

    let runtime_dir = bridge_runtime_dir().map_err(|error| {
        tracing::error!(%error, "voice upload runtime directory is unavailable");
        VoiceApiError::RuntimeUnavailable
    })?;
    let temp = create_temp_audio(&runtime_dir, format.extension, &body)
        .await
        .map_err(|error| {
            tracing::error!(%error, "failed to create private voice upload");
            VoiceApiError::RuntimeUnavailable
        })?;

    let transcription = transcribe_audio(temp.path()).await;
    if let Err(error) = temp.cleanup() {
        tracing::error!(%error, "failed to remove private voice upload");
        return Err(VoiceApiError::CleanupFailed);
    }
    let text = clean_transcript(&transcription.map_err(map_transcription_error)?);

    Ok(Json(VoiceResponse {
        text,
        bytes_received: body.len(),
        mime_type: format.mime_type,
        placeholder: false,
    }))
}

fn validate_upload(
    body_len: usize,
    content_type: Option<&str>,
) -> Result<AudioFormat, ValidationError> {
    if body_len == 0 {
        return Err(ValidationError::EmptyBody);
    }
    if body_len > super::VOICE_MAX_BYTES {
        return Err(ValidationError::PayloadTooLarge);
    }
    let content_type = content_type.ok_or(ValidationError::UnsupportedMediaType)?;
    select_audio_format(content_type).ok_or(ValidationError::UnsupportedMediaType)
}

fn select_audio_format(content_type: &str) -> Option<AudioFormat> {
    let mime_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let extension = match mime_type.as_str() {
        "audio/wav" | "audio/wave" | "audio/x-wav" | "audio/vnd.wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/webm" => "webm",
        _ => return None,
    };
    Some(AudioFormat {
        mime_type,
        extension,
    })
}

fn bridge_runtime_dir() -> io::Result<PathBuf> {
    let runtime_root = env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "XDG_RUNTIME_DIR is required for voice uploads",
        )
    })?;
    let runtime_root = PathBuf::from(runtime_root);
    if !runtime_root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "XDG_RUNTIME_DIR must be absolute",
        ));
    }

    let directory = runtime_root.join("yuos-agent-bridge");
    validate_private_directory(&directory)?;
    Ok(directory)
}

fn validate_private_directory(directory: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "voice runtime path is not a real directory",
        ));
    }
    if metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "voice runtime directory is accessible by other users",
        ));
    }
    let current_uid = fs::metadata("/proc/self")?.uid();
    if metadata.uid() != current_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "voice runtime directory is owned by another user",
        ));
    }
    Ok(())
}

async fn create_temp_audio(
    directory: &Path,
    extension: &str,
    body: &[u8],
) -> io::Result<TempAudio> {
    validate_private_directory(directory)?;
    if extension.is_empty()
        || extension.len() > 5
        || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid audio file extension",
        ));
    }

    let (path, file) = create_unique_private_file(directory, extension)?;
    let temp = TempAudio {
        path,
        cleaned: false,
    };
    let mut file = tokio::fs::File::from_std(file);
    file.write_all(body).await?;
    file.flush().await?;
    drop(file);
    Ok(temp)
}

fn create_unique_private_file(
    directory: &Path,
    extension: &str,
) -> io::Result<(PathBuf, fs::File)> {
    for _ in 0..TEMP_FILE_ATTEMPTS {
        let token = random_token()?;
        let path = directory.join(format!(".voice-{token}.{extension}"));
        match open_private_new_file(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique voice upload file",
    ))
}

fn open_private_new_file(path: &Path) -> io::Result<fs::File> {
    // create_new maps to O_CREAT|O_EXCL and rejects existing symlinks,
    // including dangling ones, instead of following them.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn random_token() -> io::Result<String> {
    let mut random = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let mut token = String::with_capacity(random.len() * 2);
    for byte in random {
        write!(&mut token, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(token)
}

fn configured_yu_bin() -> OsString {
    env::var_os("YUOS_BIN")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_YUOS_BIN))
}

async fn transcribe_audio(path: &Path) -> Result<String, TranscriptionError> {
    let yu_bin = configured_yu_bin();
    transcribe_audio_with_bin(path, &yu_bin, TRANSCRIPTION_TIMEOUT).await
}

async fn transcribe_audio_with_bin(
    path: &Path,
    yu_bin: &OsStr,
    max_duration: Duration,
) -> Result<String, TranscriptionError> {
    let mut command = Command::new(yu_bin);
    command
        .arg("model")
        .arg("transcribe")
        .arg(path)
        .arg("--format")
        .arg("json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = command.spawn().map_err(TranscriptionError::Spawn)?;
    let stdout = child.stdout.take().ok_or_else(|| {
        TranscriptionError::Communicate(io::Error::other("stdout pipe was not created"))
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        TranscriptionError::Communicate(io::Error::other("stderr pipe was not created"))
    })?;

    let communicate = async {
        let (status, stdout, stderr) = tokio::try_join!(
            child.wait(),
            read_bounded(stdout, STDOUT_LIMIT),
            read_bounded(stderr, STDERR_LIMIT),
        )?;
        Ok::<_, io::Error>((status, stdout, stderr))
    };
    let (status, stdout, stderr) = match timeout(max_duration, communicate).await {
        Ok(result) => result.map_err(TranscriptionError::Communicate)?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(TranscriptionError::Timeout);
        }
    };

    if !status.success() {
        return Err(TranscriptionError::ExitFailure {
            code: status.code(),
            stderr_bytes: stderr.bytes.len(),
            stderr_truncated: stderr.truncated,
        });
    }
    if stdout.truncated {
        return Err(TranscriptionError::StdoutTooLarge);
    }
    parse_transcript_json(&stdout.bytes).map_err(TranscriptionError::InvalidResponse)
}

async fn read_bounded<R>(mut reader: R, limit: usize) -> io::Result<CapturedOutput>
where
    R: AsyncRead + Unpin,
{
    let mut bytes = Vec::with_capacity(limit.min(8192));
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let remaining = limit.saturating_sub(bytes.len());
        let retained = remaining.min(read);
        bytes.extend_from_slice(&buffer[..retained]);
        truncated |= retained < read;
    }
    Ok(CapturedOutput { bytes, truncated })
}

fn parse_transcript_json(stdout: &[u8]) -> Result<String, TranscriptParseError> {
    #[derive(Deserialize)]
    struct Transcript {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        result: Option<TranscriptResult>,
    }

    #[derive(Deserialize)]
    struct TranscriptResult {
        #[serde(default)]
        text: Option<String>,
    }

    let response: Transcript =
        serde_json::from_slice(stdout).map_err(|_| TranscriptParseError::InvalidJson)?;
    response
        .text
        .or_else(|| response.result.and_then(|result| result.text))
        .ok_or(TranscriptParseError::MissingText)
}

fn map_transcription_error(error: TranscriptionError) -> VoiceApiError {
    match &error {
        TranscriptionError::Spawn(source) => {
            tracing::warn!(error = %source, "failed to start voice transcription command");
            VoiceApiError::BackendUnavailable
        }
        TranscriptionError::Communicate(source) => {
            tracing::warn!(error = %source, "failed to read voice transcription command");
            VoiceApiError::BackendFailed
        }
        TranscriptionError::Timeout => {
            tracing::warn!("voice transcription command timed out");
            VoiceApiError::BackendTimeout
        }
        TranscriptionError::StdoutTooLarge => {
            tracing::warn!("voice transcription command exceeded its output limit");
            VoiceApiError::InvalidBackendResponse
        }
        TranscriptionError::ExitFailure {
            code,
            stderr_bytes,
            stderr_truncated,
        } => {
            tracing::warn!(
                ?code,
                stderr_bytes,
                stderr_truncated,
                "voice transcription command exited unsuccessfully"
            );
            VoiceApiError::BackendFailed
        }
        TranscriptionError::InvalidResponse(reason) => {
            tracing::warn!(?reason, "voice transcription command returned invalid JSON");
            VoiceApiError::InvalidBackendResponse
        }
    }
}

fn clean_transcript(raw: &str) -> String {
    if let Some((_, text)) = raw.split_once("<asr_text>") {
        text.trim().to_string()
    } else {
        raw.trim().to_string()
    }
}

struct LocalSttPaths {
    server_bin: PathBuf,
    model_file: PathBuf,
    mmproj_file: PathBuf,
}

fn local_stt_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn stt_runtime_dir() -> io::Result<PathBuf> {
    let base = env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR unset"))?;
    let dir = base.join("yuos-stt");
    if !dir.exists() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    }
    Ok(dir)
}

fn stt_socket_path() -> io::Result<PathBuf> {
    Ok(stt_runtime_dir()?.join("stt.sock"))
}

fn resolve_local_stt_paths() -> Option<LocalSttPaths> {
    let home = env::var_os("YUOS_OWNER_HOME")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)?;
    let cfg_path = env::var_os("YUOS_USER_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/yuos"))
        .join("config.json");

    let mut custom_model_dir: Option<PathBuf> = None;
    if let Ok(raw) = fs::read_to_string(&cfg_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(stt) = val.get("stt")
    {
        if let Some(provider) = stt.get("provider").and_then(|v| v.as_str()) {
            let p = provider.trim().to_ascii_lowercase();
            if !p.is_empty() && !matches!(p.as_str(), "none" | "local" | "qwen3-local" | "auto") {
                return None;
            }
        }
        if let Some(dir) = stt.get("model_dir").and_then(|v| v.as_str())
            && !dir.trim().is_empty()
        {
            custom_model_dir = Some(PathBuf::from(dir.trim()));
        }
    }

    let mut model_candidates = Vec::new();
    if let Some(dir) = custom_model_dir {
        model_candidates.push(dir);
    }
    model_candidates.push(home.join(".local/share/yuos/models/qwen3-asr-1.7b/v1"));
    model_candidates.push(PathBuf::from("/var/lib/yuos/models/qwen3-asr-1.7b/v1"));

    let (model_file, mmproj_file) = model_candidates
        .into_iter()
        .find_map(|dir| find_asr_gguf_pair(&dir))?;
    let server_bin = find_llama_server(&home)?;

    Some(LocalSttPaths {
        server_bin,
        model_file,
        mmproj_file,
    })
}

fn find_asr_gguf_pair(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let entries = fs::read_dir(dir).ok()?;
    let mut ggufs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("gguf"))
        .collect();
    ggufs.sort();
    let mmproj = ggufs.iter().find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().contains("mmproj"))
    })?.clone();
    let model = ggufs.into_iter().find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.to_ascii_lowercase().contains("mmproj"))
    })?;
    Some((model, mmproj))
}

fn find_llama_server(home: &Path) -> Option<PathBuf> {
    let roots = [
        home.join(".local/share/yuos/engines"),
        PathBuf::from("/var/lib/yuos/engines"),
    ];
    for root in roots {
        let index_path = root.join("engines.json");
        if let Ok(raw) = fs::read_to_string(&index_path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(active) = val
                .pointer("/engines/llama-cpp/active")
                .and_then(|v| v.as_str())
            && !active.is_empty()
        {
            let base = root.join("llama-cpp").join(active);
            for candidate in [base.join("bin/llama-server"), base.join("llama-server")] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

async fn local_stt_healthy(sock: &Path) -> bool {
    let work = async {
        let mut stream = UnixStream::connect(sock).await.ok()?;
        stream
            .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .ok()?;
        let mut buf = [0u8; 64];
        let n = stream.read(&mut buf).await.ok()?;
        let head = std::str::from_utf8(&buf[..n]).ok()?;
        Some(head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200"))
    };
    timeout(Duration::from_secs(2), work)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

fn available_vulkan_device(server_bin: &Path) -> Option<String> {
    let mut probe = std::process::Command::new(server_bin);
    probe
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(lib_dir) = server_bin.parent() {
        let mut library_paths = vec![lib_dir.to_path_buf()];
        if let Some(existing) = env::var_os("LD_LIBRARY_PATH") {
            library_paths.extend(env::split_paths(&existing));
        }
        if let Ok(joined) = env::join_paths(library_paths) {
            probe.env("LD_LIBRARY_PATH", joined);
        }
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

async fn ensure_local_stt_ready() -> io::Result<PathBuf> {
    let sock = stt_socket_path()?;
    if sock.exists() && local_stt_healthy(&sock).await {
        return Ok(sock);
    }
    let _guard = local_stt_lock().lock().await;
    if sock.exists() && local_stt_healthy(&sock).await {
        return Ok(sock);
    }
    let paths = resolve_local_stt_paths()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "local STT model or llama-server not installed"))?;

    let started_by_systemd = Command::new("systemctl")
        .args(["--user", "start", "--no-block", "yuos-stt.service"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());

    if started_by_systemd {
        let wait_systemd = Instant::now() + Duration::from_secs(12);
        while Instant::now() < wait_systemd {
            if sock.exists() && local_stt_healthy(&sock).await {
                return Ok(sock);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    // Start detached resident llama-server directly on the shared socket.
    let _ = fs::remove_file(&sock);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .to_string();
    let mut cmd = std::process::Command::new(&paths.server_bin);
    cmd.arg("--model")
        .arg(&paths.model_file)
        .arg("--mmproj")
        .arg(&paths.mmproj_file)
        .arg("--host")
        .arg(&sock)
        .arg("--ctx-size")
        .arg("4096")
        .arg("--threads")
        .arg(&threads)
        .arg("--threads-batch")
        .arg(&threads)
        .arg("--flash-attn")
        .arg("on")
        .arg("--no-webui")
        .arg("--log-disable")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(device) = available_vulkan_device(&paths.server_bin) {
        cmd.arg("--device")
            .arg(device)
            .arg("--n-gpu-layers")
            .arg("99");
    }
    if let Some(lib_dir) = paths.server_bin.parent() {
        let mut ld = vec![lib_dir.to_path_buf()];
        if let Some(existing) = env::var_os("LD_LIBRARY_PATH") {
            ld.extend(env::split_paths(&existing));
        }
        if let Ok(joined) = env::join_paths(ld) {
            cmd.env("LD_LIBRARY_PATH", joined);
        }
    }
    let mut child = cmd.spawn()?;
    if let Ok(dir) = stt_runtime_dir() {
        let _ = fs::write(dir.join("stt.pid"), child.id().to_string());
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if sock.exists() && local_stt_healthy(&sock).await {
            return Ok(sock);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "timed out waiting for local llama-server STT",
    ))
}

async fn transcribe_local_resident(body: &[u8], format: &AudioFormat) -> io::Result<String> {
    let sock = ensure_local_stt_ready().await?;
    let _guard = local_stt_lock().lock().await;

    let boundary = "----yuosVoiceBoundary7f9a2c4e";
    let mut payload = Vec::with_capacity(body.len() + 512);
    payload.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voice.{}\"\r\nContent-Type: {}\r\n\r\n",
            format.extension, format.mime_type
        )
        .as_bytes(),
    );
    payload.extend_from_slice(body);
    payload.extend_from_slice(
        format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nqwen3-asr-1.7b\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n--{boundary}--\r\n"
        )
        .as_bytes(),
    );

    let header = format!(
        "POST /v1/audio/transcriptions HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );

    let response_bytes = timeout(TRANSCRIPTION_TIMEOUT, async {
        let mut stream = UnixStream::connect(&sock).await?;
        stream.write_all(header.as_bytes()).await?;
        stream.write_all(&payload).await?;
        stream.flush().await?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await?;
        Ok::<_, io::Error>(raw)
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "local STT request timed out"))??;

    let split = response_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed HTTP response"))?;
    let head_str = std::str::from_utf8(&response_bytes[..split])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP headers"))?;
    let status_ok = head_str
        .lines()
        .next()
        .is_some_and(|line| line.contains(" 200 "));
    if !status_ok {
        return Err(io::Error::other(format!(
            "local STT HTTP error: {}",
            head_str.lines().next().unwrap_or("")
        )));
    }
    let chunked = head_str.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    let raw_body = &response_bytes[split + 4..];
    let json_bytes = if chunked {
        decode_chunked(raw_body)?
    } else {
        raw_body.to_vec()
    };

    let text = parse_transcript_json(&json_bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid STT JSON"))?;
    Ok(clean_transcript(&text))
}

fn decode_chunked(mut input: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let pos = input
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk header"))?;
        let size_str = std::str::from_utf8(&input[..pos])
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk size"))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk hex"))?;
        input = &input[pos + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size + 2 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated chunk"));
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/routes/voice.rs"
    ));
}
