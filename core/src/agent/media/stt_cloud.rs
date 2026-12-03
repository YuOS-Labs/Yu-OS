//! Generic cloud STT provider — covers OpenAI's
//! `POST /v1/audio/transcriptions` multipart shape and any
//! backend that mimics it (Groq, xAI, Mistral Voxtral, custom
//! OpenAI-compatible STT gateway).
//!
//! Wire format (multipart/form-data):
//!   - `file`               audio bytes + filename + MIME
//!   - `model`              e.g. `whisper-1`, `gpt-4o-transcribe`
//!   - `language`           ISO-639-1 (optional)
//!   - `response_format`    `json` (default) or caller-supplied
//!
//! Successful JSON shape (verbose_json upgrade hooks segments in
//! when present, else uses the flat top-level `text`):
//!   { "text": "...", "language": "en",
//!     "segments": [{ "start": s, "end": s, "text": "..." }] }

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;

use crate::config::SttConfig;
use crate::model::tasks::stt::{self as model_stt, SpeechToText, SttError, SttMode};

use super::stt::{SttProvider, SttRequest, SttResponse, SttSegment};
use super::tts::AudioFormat;
use super::MediaError;

const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
const DEFAULT_GROQ_BASE: &str = "https://api.groq.com/openai/v1";
const DEFAULT_XAI_BASE: &str = "https://api.x.ai/v1";
const DEFAULT_MISTRAL_BASE: &str = "https://api.mistral.ai/v1";

pub const PROVIDER_ALIASES: &[&str] = &["openai", "groq", "xai", "mistral", "custom"];

pub fn default_base_url_for(alias: &str) -> &'static str {
    match alias {
        "groq" => DEFAULT_GROQ_BASE,
        "xai" => DEFAULT_XAI_BASE,
        "mistral" => DEFAULT_MISTRAL_BASE,
        _ => DEFAULT_OPENAI_BASE,
    }
}

#[derive(Debug, Clone)]
pub struct CloudSttConfig {
    pub alias: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub extra_headers: HashMap<String, String>,
    pub request_timeout: Duration,
}

impl CloudSttConfig {
    pub fn for_alias(alias: &str, model: impl Into<String>) -> Self {
        Self {
            alias: alias.to_string(),
            base_url: default_base_url_for(alias).to_string(),
            api_key: None,
            model: model.into(),
            extra_headers: HashMap::new(),
            request_timeout: Duration::from_secs(120),
        }
    }
}

pub struct CloudSttProvider {
    cfg: CloudSttConfig,
}

impl CloudSttProvider {
    pub fn new(cfg: CloudSttConfig) -> Self {
        // Per-request safe client; see `media/util.rs`.
        Self { cfg }
    }

    fn endpoint(&self) -> String {
        let base = self.cfg.base_url.trim_end_matches('/');
        format!("{base}/audio/transcriptions")
    }
}

/// File extension and MIME type to attach to the multipart `file`
/// field. The OpenAI / Groq endpoints rely on the file extension
/// to infer the codec, so the filename matters even when the MIME
/// is generic.
pub fn audio_format_filename(fmt: AudioFormat) -> (&'static str, &'static str) {
    match fmt {
        AudioFormat::Wav => ("audio.wav", "audio/wav"),
        AudioFormat::Mp3 => ("audio.mp3", "audio/mpeg"),
        AudioFormat::Ogg => ("audio.ogg", "audio/ogg"),
        AudioFormat::Pcm16 => ("audio.pcm", "application/octet-stream"),
        AudioFormat::Other => ("audio.bin", "application/octet-stream"),
    }
}

#[derive(Debug, Deserialize)]
struct WireSegment {
    start: f64,
    end: f64,
    text: String,
}

#[derive(Debug, Deserialize)]
struct WireResponse {
    text: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    segments: Option<Vec<WireSegment>>,
}

pub fn parse_response(bytes: &[u8]) -> Result<SttResponse, MediaError> {
    let parsed: WireResponse =
        serde_json::from_slice(bytes).map_err(|e| MediaError::Parse(e.to_string()))?;
    Ok(media_response(parsed))
}

fn media_response(parsed: WireResponse) -> SttResponse {
    let segments = parsed
        .segments
        .unwrap_or_default()
        .into_iter()
        .map(|s| SttSegment {
            start_ms: (s.start * 1000.0).max(0.0) as u32,
            end_ms: (s.end * 1000.0).max(0.0) as u32,
            text: s.text,
        })
        .collect();
    SttResponse {
        text: parsed.text,
        language: parsed.language,
        segments,
    }
}

pub(super) struct AzureSttProvider(Result<model_stt::azure::AzureStt, String>);

impl AzureSttProvider {
    pub(super) fn from_config(cfg: &SttConfig) -> Self {
        Self(model_stt::azure::AzureStt::from_config(cfg))
    }
}

#[async_trait]
impl SttProvider for AzureSttProvider {
    fn name(&self) -> &str {
        "azure"
    }

    fn is_configured(&self) -> bool {
        self.0.as_ref().is_ok_and(SpeechToText::is_configured)
    }

    async fn transcribe(&self, request: SttRequest) -> Result<SttResponse, MediaError> {
        let provider = self
            .0
            .as_ref()
            .map_err(|e| MediaError::InvalidRequest(e.clone()))?;
        if !provider.is_configured() {
            return Err(MediaError::NotConfigured("azure".into()));
        }
        let response = provider
            .transcribe(model_stt::SttRequest {
                audio: request.audio,
                filename: audio_format_filename(request.format).0.into(),
                language: request.language,
                prompt: None,
                response_format: request.response_hint,
                temperature: None,
                mode: SttMode::Transcribe,
            })
            .await
            .map_err(|error| match error {
                SttError::NotConfigured => MediaError::NotConfigured("azure".into()),
                error @ SttError::Auth => MediaError::Provider {
                    status: 401,
                    message: error.to_string(),
                },
                error @ SttError::RateLimited { .. } => MediaError::Provider {
                    status: 429,
                    message: error.to_string(),
                },
                SttError::Provider { status, message } => MediaError::Provider { status, message },
                SttError::Transport(message) => MediaError::Transport(message),
                SttError::Parse(message) => MediaError::Parse(message),
                SttError::InvalidInput(message) => MediaError::InvalidRequest(message),
            })?;
        if response.raw.is_string() {
            return Ok(SttResponse {
                text: response.text,
                language: None,
                segments: Vec::new(),
            });
        }
        serde_json::from_value(response.raw)
            .map(media_response)
            .map_err(|e| MediaError::Parse(e.to_string()))
    }
}

pub(super) struct LocalSttProvider {
    alias: String,
    inner: crate::model::tasks::llama_stt::LlamaStt,
}

impl LocalSttProvider {
    pub(super) fn from_config(alias: &str, cfg: &SttConfig) -> Self {
        Self {
            alias: alias.to_string(),
            inner: crate::model::tasks::llama_stt::build_from_config(cfg),
        }
    }
}

#[async_trait]
impl SttProvider for LocalSttProvider {
    fn name(&self) -> &str {
        &self.alias
    }

    fn is_configured(&self) -> bool {
        self.inner.is_configured()
    }

    async fn transcribe(&self, request: SttRequest) -> Result<SttResponse, MediaError> {
        request.validate()?;
        if !self.inner.is_configured() {
            return Err(MediaError::NotConfigured(self.alias.clone()));
        }
        let response = self
            .inner
            .transcribe(model_stt::SttRequest {
                audio: request.audio,
                filename: audio_format_filename(request.format).0.into(),
                language: request.language,
                prompt: None,
                response_format: Some("json".into()),
                temperature: None,
                mode: SttMode::Transcribe,
            })
            .await
            .map_err(|error| match error {
                SttError::NotConfigured => MediaError::NotConfigured(self.alias.clone()),
                error @ SttError::Auth => MediaError::Provider {
                    status: 401,
                    message: error.to_string(),
                },
                error @ SttError::RateLimited { .. } => MediaError::Provider {
                    status: 429,
                    message: error.to_string(),
                },
                SttError::Provider { status, message } => MediaError::Provider { status, message },
                SttError::Transport(message) => MediaError::Transport(message),
                SttError::Parse(message) => MediaError::Parse(message),
                SttError::InvalidInput(message) => MediaError::InvalidRequest(message),
            })?;
        Ok(SttResponse {
            text: response.text,
            language: response.language,
            segments: Vec::new(),
        })
    }
}

#[async_trait]
impl SttProvider for CloudSttProvider {
    fn name(&self) -> &str {
        self.cfg.alias.as_str()
    }

    fn is_configured(&self) -> bool {
        self.cfg.api_key.is_some()
    }

    async fn transcribe(&self, request: SttRequest) -> Result<SttResponse, MediaError> {
        request.validate()?;
        if self.cfg.api_key.is_none() {
            return Err(MediaError::NotConfigured(self.cfg.alias.clone()));
        }

        let (filename, mime) = audio_format_filename(request.format);
        let response_format = request
            .response_hint
            .clone()
            .unwrap_or_else(|| "verbose_json".to_string());
        let part = Part::bytes(request.audio)
            .file_name(filename)
            .mime_str(mime)
            .map_err(|e| MediaError::InvalidRequest(e.to_string()))?;

        let mut form = Form::new()
            .part("file", part)
            .text("model", self.cfg.model.clone())
            .text("response_format", response_format);
        if let Some(lang) = request.language {
            form = form.text("language", lang);
        }

        let endpoint = self.endpoint();
        let url = reqwest::Url::parse(&endpoint)
            .map_err(|e| MediaError::InvalidRequest(format!("invalid endpoint url: {e}")))?;
        let client = super::util::build_safe_client(&url, self.cfg.request_timeout).await?;
        let mut http = client.post(url).multipart(form);
        if let Some(key) = &self.cfg.api_key {
            http = http.bearer_auth(key);
        }
        for (k, v) in &self.cfg.extra_headers {
            http = http.header(k.as_str(), v.as_str());
        }

        let resp = http
            .send()
            .await
            .map_err(|e| MediaError::Transport(e.to_string()))?;
        let status = resp.status();
        let bytes =
            super::util::read_bytes_capped(resp, super::util::MAX_TEXT_BODY_BYTES, "stt_cloud")
                .await?;

        if !status.is_success() {
            let preview = body_preview(&bytes);
            return Err(MediaError::Provider {
                status: status.as_u16(),
                message: preview,
            });
        }

        parse_response(&bytes)
    }
}

fn body_preview(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    super::util::preview(&text, 512)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/media/stt_cloud.rs"
    ));
}
