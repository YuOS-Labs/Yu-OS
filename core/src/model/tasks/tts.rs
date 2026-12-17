//! Text-to-speech task — local MeloTTS and remote speech providers.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::config::TtsConfig;

// =====================================================================
// Public types
// =====================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TtsRequest {
    pub text: String,
    /// e.g. `alloy`, `echo`, `fable`, `onyx`, `nova`, `shimmer`.
    pub voice: Option<String>,
    /// `mp3` | `opus` | `aac` | `flac` | `wav` | `pcm`.
    pub format: Option<String>,
    /// Speed [0.25 .. 4.0]. Provider-clamped.
    pub speed: Option<f32>,
    /// Optional system instruction (gpt-4o-mini-tts supports this).
    pub instructions: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TtsResponse {
    pub audio: Vec<u8>,
    pub format: String,
    pub model: String,
}

#[derive(Debug, thiserror::Error)]
pub enum TtsError {
    #[error("not configured: set [tts] block in config.json")]
    NotConfigured,
    #[error("authentication failed: bad or missing API key")]
    Auth,
    #[error("rate limited (retry after {retry_after_ms}ms)")]
    RateLimited { retry_after_ms: u64 },
    #[error("provider returned error: {status} — {message}")]
    Provider { status: u16, message: String },
    #[error("transport: {0}")]
    Transport(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

#[async_trait]
pub trait TextToSpeech: Send + Sync {
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    fn is_configured(&self) -> bool;
    async fn synthesize(&self, request: TtsRequest) -> Result<TtsResponse, TtsError>;
}

// =====================================================================
// Factory
// =====================================================================

pub fn build_default() -> Result<Option<Box<dyn TextToSpeech>>, String> {
    build_from(&crate::config::current_snapshot().tts)
}

pub fn build_from(cfg: &TtsConfig) -> Result<Option<Box<dyn TextToSpeech>>, String> {
    match cfg.provider.as_str() {
        "none" | "" => Ok(None),
        "local" => Ok(Some(Box::new(LocalMeloTts::new(cfg)?))),
        "openai" | "xai" | "deepseek" | "openrouter" | "ollama" => {
            Ok(Some(Box::new(OpenAICompatTts::from_config(cfg))))
        }
        "edge" | "edge-tts" => Ok(Some(Box::new(EdgeTtsTask::from_config(cfg)))),
        other => Err(format!("unknown tts provider: {other}")),
    }
}

pub const SHERPA_BINARY: &str = "sherpa-onnx-offline-tts";

pub fn validate_local_speed(speed: f32) -> Result<(), String> {
    if (0.5..=2.0).contains(&speed) {
        Ok(())
    } else {
        Err("local TTS speed must be between 0.5 and 2.0".into())
    }
}

pub(crate) fn normalize_melo_text(text: &str) -> String {
    let mut sentences = Vec::new();
    for line in text.lines() {
        let mut line = line.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        if let Some((number, label)) = line.split_once(". ") {
            if !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()) {
                line = label;
            }
        }
        for prefix in ["- ", "* ", "• ", "· ", "> ", "# ", "## ", "### "] {
            if let Some(rest) = line.strip_prefix(prefix) {
                line = rest.trim();
                break;
            }
        }
        let line = line
            .replace("**", "")
            .replace("__", "")
            .replace("~~", "")
            .replace('`', "")
            .replace("（", "，")
            .replace('）', " ")
            .replace('(', "，")
            .replace(')', " ")
            .replace("°C", " 摄氏度")
            .replace("°F", " 华氏度")
            .replace("km/h", " 公里每小时")
            .replace("mph", " 英里每小时")
            .replace(" / ", "，")
            .replace('~', " 到 ")
            .replace('·', "，")
            .replace(" — ", "，");
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cjk = line.chars().any(|ch| matches!(ch as u32, 0x3400..=0x9fff));
        static PERCENT: OnceLock<regex::Regex> = OnceLock::new();
        let percent = PERCENT.get_or_init(|| {
            regex::Regex::new(r"(\d+(?:\.\d+)?)\s*%").expect("valid percent pattern")
        });
        let line = percent
            .replace_all(line, |captures: &regex::Captures<'_>| {
                if cjk {
                    format!("百分之{}", &captures[1])
                } else {
                    format!("{} percent", &captures[1])
                }
            })
            .into_owned()
            .replace('%', " percent");
        let line = strip_markdown_links(&line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let line = if line
            .chars()
            .last()
            .is_some_and(|ch| matches!(ch, '.' | '!' | '?' | '。' | '！' | '？' | ';' | '；'))
        {
            line.to_string()
        } else {
            format!("{line}。")
        };
        sentences.push(line);
    }
    sentences.join(" ")
}

fn strip_markdown_links(text: &str) -> String {
    static MARKDOWN_LINK: OnceLock<regex::Regex> = OnceLock::new();
    MARKDOWN_LINK
        .get_or_init(|| regex::Regex::new(r"\[([^\]]+)\]\([^)]+\)").expect("valid link pattern"))
        .replace_all(text, "$1")
        .into_owned()
}

pub struct LocalMeloTts {
    bin: std::path::PathBuf,
    model_dir: std::path::PathBuf,
    speed: f32,
    timeout: Duration,
}

impl LocalMeloTts {
    pub fn new(cfg: &TtsConfig) -> Result<Self, String> {
        use crate::model::catalog::{runtime_model_dir, MELOTTS_ID};
        if cfg.model != MELOTTS_ID {
            return Err(format!("local TTS requires model {MELOTTS_ID}"));
        }
        validate_local_speed(cfg.speed)?;
        let model_dir = runtime_model_dir(MELOTTS_ID).ok_or_else(|| {
            format!("local TTS model unavailable; run `yu model download {MELOTTS_ID}`")
        })?;
        let bin = crate::engine_pkg::active_binary_path("sherpa-onnx", SHERPA_BINARY).ok_or_else(
            || "sherpa-onnx is not installed; run `yu engine update sherpa-onnx`".to_string(),
        )?;
        Ok(Self {
            bin,
            model_dir,
            speed: cfg.speed,
            timeout: Duration::from_secs(cfg.request_timeout),
        })
    }
}

#[async_trait]
impl TextToSpeech for LocalMeloTts {
    fn name(&self) -> &str {
        "local"
    }

    fn model(&self) -> &str {
        crate::model::catalog::MELOTTS_ID
    }

    fn is_configured(&self) -> bool {
        true
    }

    async fn synthesize(&self, request: TtsRequest) -> Result<TtsResponse, TtsError> {
        use std::process::Stdio;
        let text = normalize_melo_text(&request.text);
        if text.trim().is_empty() {
            return Err(TtsError::InvalidInput("text must not be empty".into()));
        }
        if request
            .format
            .as_deref()
            .is_some_and(|format| !format.eq_ignore_ascii_case("wav"))
        {
            return Err(TtsError::InvalidInput("local TTS only supports WAV".into()));
        }
        let speed = request.speed.unwrap_or(self.speed);
        validate_local_speed(speed).map_err(TtsError::InvalidInput)?;
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            return Err(TtsError::Transport(
                "local TTS must run as a non-root user".into(),
            ));
        }

        #[cfg(unix)]
        if crate::model::ipc::should_use_broker() {
            use base64::Engine as _;
            use crate::model::broker::adapter::{
                BrokerRequest, BrokerResponse, ModelSpec, Priority,
            };

            let spec = ModelSpec {
                id: format!("tts:{}", self.model()),
                task: crate::model::registry::Task::Tts,
                engine: crate::model::broker::onnx_adapter::ENGINE_NAME.into(),
                model_path: self.model_dir.clone(),
                mmproj_path: None,
                ctx_size: 0,
                idle_timeout_secs: 300,
            };
            let resp = crate::model::ipc::infer(
                spec,
                Priority::Realtime,
                BrokerRequest::Synthesize {
                    text: request.text,
                    speed,
                },
                self.timeout,
            )
            .await
            .map_err(TtsError::Transport)?;
            if let BrokerResponse::Synthesize {
                audio_base64,
                format,
                ..
            } = resp
            {
                let audio = base64::engine::general_purpose::STANDARD
                    .decode(audio_base64.trim())
                    .map_err(|e| TtsError::Transport(format!("decode tts wav: {e}")))?;
                return Ok(TtsResponse {
                    audio,
                    format,
                    model: self.model().into(),
                });
            }
            return Err(TtsError::Transport("unexpected broker response for tts".into()));
        }

        let io_error = |error: std::io::Error| TtsError::Transport(error.to_string());
        let dir = tempfile::tempdir().map_err(io_error)?;
        let wav = dir.path().join("speech.wav");
        let mut output_arg = std::ffi::OsString::from("--output-filename=");
        output_arg.push(&wav);
        let mut process = tokio::process::Command::new(&self.bin);
        process
            .current_dir(&self.model_dir)
            .args([
                "--vits-model=model.onnx",
                "--vits-lexicon=lexicon.txt",
                "--vits-tokens=tokens.txt",
                "--tts-rule-fsts=date.fst,number.fst,phone.fst,new_heteronym.fst",
                "--num-threads=4",
                "--tts-max-num-sentences=1",
                "--tts-silence-scale=0.6",
            ])
            .arg(format!("--vits-length-scale={}", speed.recip()))
            .arg(output_arg)
            .arg("--")
            .arg(&text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let status = if self.timeout.is_zero() {
            process.status().await
        } else {
            tokio::time::timeout(self.timeout, process.status())
                .await
                .map_err(|_| TtsError::Transport("local TTS timed out".into()))?
        }
        .map_err(io_error)?;
        if !status.success() {
            return Err(TtsError::Transport(format!(
                "sherpa-onnx exited with {status}"
            )));
        }
        let audio = tokio::fs::read(wav).await.map_err(io_error)?;
        Ok(TtsResponse {
            audio,
            format: "wav".into(),
            model: self.model().into(),
        })
    }
}

// =====================================================================
// OpenAI-compatible TTS
// =====================================================================

const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";

pub struct OpenAICompatTts {
    alias: String,
    base_url: String,
    api_key: Option<String>,
    model: String,
    extra_headers: HashMap<String, String>,
    default_voice: String,
    default_format: String,
    client: reqwest::Client,
}

impl OpenAICompatTts {
    pub fn from_config(cfg: &TtsConfig) -> Self {
        let alias = cfg.provider.clone();
        let base_url = cfg
            .base_url
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_OPENAI_BASE.to_string());
        let base_url = base_url.trim_end_matches('/').to_string();

        let api_key = crate::agent::llm::construction::resolve_process_api_key(
            cfg.api_key_credential.as_deref(),
            cfg.api_key_env.as_deref(),
        )
        .ok()
        .flatten();

        let timeout = if cfg.request_timeout == 0 {
            Duration::from_secs(0)
        } else {
            Duration::from_secs(cfg.request_timeout)
        };
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            alias,
            base_url,
            api_key,
            model: cfg.model.clone(),
            extra_headers: cfg.extra_headers.clone(),
            default_voice: cfg.default_voice.clone(),
            default_format: cfg.default_format.clone(),
            client,
        }
    }

    fn endpoint(&self) -> String {
        let (base, query) = match self.base_url.split_once('?') {
            Some((b, q)) => (b.trim_end_matches('/'), Some(q)),
            None => (self.base_url.as_str(), None),
        };
        match query {
            Some(q) => format!("{base}/audio/speech?{q}"),
            None => format!("{base}/audio/speech"),
        }
    }
}

#[async_trait]
impl TextToSpeech for OpenAICompatTts {
    fn name(&self) -> &str {
        &self.alias
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    async fn synthesize(&self, request: TtsRequest) -> Result<TtsResponse, TtsError> {
        if request.text.trim().is_empty() {
            return Err(TtsError::InvalidInput("text must not be empty".into()));
        }
        let voice = request.voice.unwrap_or_else(|| self.default_voice.clone());
        let format = request
            .format
            .unwrap_or_else(|| self.default_format.clone());

        // Azure deployment URLs encode the model in the path.
        let is_azure_deployment = self.base_url.contains("/deployments/");

        let mut body = serde_json::json!({
            "input": request.text,
            "voice": voice,
            "response_format": format,
        });
        if let Some(obj) = body.as_object_mut() {
            if !is_azure_deployment {
                obj.insert(
                    "model".into(),
                    serde_json::Value::String(self.model.clone()),
                );
            }
            if let Some(s) = request.speed {
                obj.insert("speed".into(), serde_json::json!(s));
            }
            if let Some(i) = request.instructions {
                obj.insert("instructions".into(), serde_json::Value::String(i));
            }
        }

        let mut http = self
            .client
            .post(self.endpoint())
            .header("Content-Type", "application/json")
            .json(&body);
        if let Some(key) = &self.api_key {
            http = http.bearer_auth(key);
        }
        for (k, v) in &self.extra_headers {
            http = http.header(k.as_str(), v.as_str());
        }
        let resp = http
            .send()
            .await
            .map_err(|e| TtsError::Transport(e.to_string()))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| TtsError::Transport(e.to_string()))?;
        if !status.is_success() {
            return Err(classify_http_error(status.as_u16(), &bytes));
        }
        Ok(TtsResponse {
            audio: bytes.to_vec(),
            format,
            model: self.model.clone(),
        })
    }
}

fn classify_http_error(status: u16, bytes: &[u8]) -> TtsError {
    let message = serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).chars().take(400).collect());
    match status {
        401 | 403 => TtsError::Auth,
        429 => TtsError::RateLimited {
            retry_after_ms: 1000,
        },
        _ => TtsError::Provider { status, message },
    }
}

// =====================================================================
// Edge TTS adapter
//
// `agent::media::tts_edge::EdgeTtsProvider` is the canonical Edge
// implementation (used by the agent's media registry). The `yu model
// speak` CLI plumbs through this `TextToSpeech` trait, so we wrap the
// canonical provider in a thin adapter that translates the request /
// response / error types.
// =====================================================================

const EDGE_PROVIDER_NAME: &str = "edge-tts";

pub struct EdgeTtsTask {
    inner: crate::agent::media::tts_edge::EdgeTtsProvider,
    /// `cfg.model` is meaningless for Edge (the voice IS the model)
    /// but the trait surface still wants a value, so we report the
    /// configured `default_voice` here (or the canonical default).
    reported_model: String,
    default_format: String,
}

impl EdgeTtsTask {
    pub fn from_config(cfg: &TtsConfig) -> Self {
        let default_voice = if cfg.default_voice.is_empty() {
            None
        } else {
            Some(cfg.default_voice.clone())
        };
        let request_timeout = if cfg.request_timeout == 0 {
            Duration::from_secs(0)
        } else {
            Duration::from_secs(cfg.request_timeout)
        };
        let mut ec = crate::agent::media::tts_edge::EdgeTtsConfig {
            default_voice: default_voice.clone(),
            extra_headers: cfg.extra_headers.clone(),
            request_timeout,
            ..crate::agent::media::tts_edge::EdgeTtsConfig::default()
        };
        if let Some(b) = cfg.base_url.as_ref().filter(|s| !s.is_empty()) {
            ec.base_url = b.clone();
        }
        let reported_model = default_voice.unwrap_or_else(|| "en-US-AriaNeural".to_string());
        let default_format = if cfg.default_format.is_empty() {
            "mp3".to_string()
        } else {
            cfg.default_format.clone()
        };
        Self {
            inner: crate::agent::media::tts_edge::EdgeTtsProvider::new(ec),
            reported_model,
            default_format,
        }
    }
}

#[async_trait]
impl TextToSpeech for EdgeTtsTask {
    fn name(&self) -> &str {
        EDGE_PROVIDER_NAME
    }

    fn model(&self) -> &str {
        &self.reported_model
    }

    fn is_configured(&self) -> bool {
        // No API key required.
        true
    }

    async fn synthesize(&self, request: TtsRequest) -> Result<TtsResponse, TtsError> {
        if request.text.trim().is_empty() {
            return Err(TtsError::InvalidInput("text must not be empty".into()));
        }
        let format_str = request
            .format
            .clone()
            .unwrap_or_else(|| self.default_format.clone());
        let format = parse_audio_format(&format_str)?;
        let media_req = crate::agent::media::tts::TtsRequest {
            text: request.text,
            voice: request.voice,
            language: None,
            speed: request.speed,
            format: Some(format),
        };
        // `synthesize` lives on the canonical `TtsProvider` trait.
        use crate::agent::media::tts::TtsProvider as _;
        let resp = self
            .inner
            .synthesize(media_req)
            .await
            .map_err(media_error_to_tts_error)?;
        Ok(TtsResponse {
            audio: resp.audio,
            format: format_str,
            model: self.reported_model.clone(),
        })
    }
}

/// Convert a user-facing format string (`"mp3"`, `"wav"`, `"ogg"`,
/// `"pcm"`) into the typed [`AudioFormat`]. Any other value (including
/// OpenAI-only formats like `"opus"`, `"aac"`, `"flac"`) is rejected
/// with a useful error — Edge has a fixed format menu.
fn parse_audio_format(s: &str) -> Result<crate::agent::media::tts::AudioFormat, TtsError> {
    use crate::agent::media::tts::AudioFormat;
    match s.to_ascii_lowercase().as_str() {
        "mp3" => Ok(AudioFormat::Mp3),
        "wav" | "riff" | "pcm-wav" => Ok(AudioFormat::Wav),
        "ogg" | "opus-ogg" => Ok(AudioFormat::Ogg),
        "pcm" | "raw" | "pcm16" => Ok(AudioFormat::Pcm16),
        other => Err(TtsError::InvalidInput(format!(
            "edge tts does not support format '{other}' — use mp3 | wav | ogg | pcm"
        ))),
    }
}

/// Translate `MediaError` (returned by the canonical media provider)
/// to `TtsError` (the model-task trait's error type). Keeps the
/// classifications aligned with `OpenAICompatTts::synthesize`.
fn media_error_to_tts_error(e: crate::agent::media::MediaError) -> TtsError {
    use crate::agent::media::MediaError;
    match e {
        MediaError::NotConfigured(_) => TtsError::Auth,
        MediaError::InvalidRequest(msg) => TtsError::InvalidInput(msg),
        MediaError::Transport(msg) => TtsError::Transport(msg),
        MediaError::Provider { status, message } => TtsError::Provider { status, message },
        MediaError::Parse(msg) => TtsError::Provider {
            status: 0,
            message: msg,
        },
        MediaError::Internal(msg) => TtsError::Transport(msg),
    }
}

// =====================================================================
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/model/tasks/tts.rs"
    ));
}
