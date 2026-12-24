//! Runtime-agnostic adapter contract for local model execution.
//!
//! The broker schedules, budgets, loads and evicts models solely through
//! [`RuntimeAdapter`]. Concrete inference runtimes (`llama-cpp`, `sherpa-onnx`,
//! or future engines such as ONNX GenAI / OpenVINO / Candle) plug in via
//! [`AdapterRegistry`] without changing broker scheduling or callers.

use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::model::registry::Task;

/// Inference scheduling priority. Higher-priority work jumps ahead of lower
/// priority work in the broker queue.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    /// Voice dictation (STT) and speech output (TTS).
    Realtime = 0,
    /// Interactive chat (LLM) and single-query semantic routing.
    #[default]
    Interactive = 1,
    /// Bulk file indexing and background maintenance.
    Background = 2,
}

/// Static capabilities advertised by a runtime adapter.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AdapterCapabilities {
    /// Whether this runtime supports reusable KV prefix caching.
    pub kv_prefix_cache: bool,
    /// Whether loaded models remain resident in memory between calls.
    pub resident: bool,
}

/// Declarative description of one local model instance managed by the broker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Stable instance identifier (e.g. `stt:qwen3-asr-1.7b`).
    pub id: String,
    /// Task performed by this model.
    pub task: Task,
    /// Runtime adapter name registered in [`AdapterRegistry`] (e.g. `llama-cpp`, `sherpa-onnx`).
    pub engine: String,
    /// Primary model file or directory path.
    pub model_path: PathBuf,
    /// Optional multimodal projector file (e.g. audio encoder for ASR).
    #[serde(default)]
    pub mmproj_path: Option<PathBuf>,
    /// Context window size (tokens); 0 lets the adapter choose its task default.
    #[serde(default)]
    pub ctx_size: u32,
    /// Seconds of idleness before automatic unload; 0 keeps the model loaded.
    #[serde(default = "default_idle_secs")]
    pub idle_timeout_secs: u64,
}

fn default_idle_secs() -> u64 {
    300
}

impl ModelSpec {
    /// Never evicted, and left out of the memory budget that on-demand models share.
    pub fn always_resident(&self) -> bool {
        self.idle_timeout_secs == 0
    }

    pub fn idle_timeout(&self) -> Duration {
        Duration::from_secs(self.idle_timeout_secs.max(15))
    }
}

/// Chat message passed through the broker for local LLM inference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Task-level inference request routed through the broker.
///
/// Externally tagged, like [`BrokerResponse`]: an internally tagged enum cannot
/// read floats when serde_json's arbitrary_precision feature is enabled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerRequest {
    Chat {
        messages: Vec<ChatMessage>,
        #[serde(default)]
        max_tokens: u32,
        #[serde(default)]
        temperature: Option<f32>,
        /// Reuse KV prefix cache when the underlying runtime supports it.
        #[serde(default = "default_true")]
        cache_prompt: bool,
    },
    Embed {
        inputs: Vec<String>,
        #[serde(default)]
        model_name: Option<String>,
    },
    Transcribe {
        audio_base64: String,
        filename: String,
        #[serde(default)]
        language: Option<String>,
    },
    Synthesize {
        text: String,
        #[serde(default = "default_speed")]
        speed: f32,
    },
}

fn default_true() -> bool {
    true
}

fn default_speed() -> f32 {
    1.0
}

/// Task-level inference reply returned by the broker.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerResponse {
    Chat {
        text: String,
        finish_reason: String,
        prompt_tokens: u32,
        completion_tokens: u32,
    },
    Embed {
        embeddings: Vec<Vec<f32>>,
        model: String,
        dim: usize,
        prompt_tokens: u32,
        total_tokens: u32,
    },
    Transcribe {
        text: String,
        language: Option<String>,
        model: String,
        raw: serde_json::Value,
    },
    Synthesize {
        audio_base64: String,
        format: String,
        model: String,
    },
}

/// Incremental SSE chunk emitted by streaming local LLM chat inference.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamChunk {
    TextDelta {
        text: String,
    },
    Done {
        finish_reason: String,
        prompt_tokens: u32,
        completion_tokens: u32,
    },
    Error {
        message: String,
    },
}

/// Opaque runtime-owned handle returned by [`RuntimeAdapter::load`].
pub struct LoadedHandle {
    pub pid: Option<u32>,
    pub inner: Arc<dyn Any + Send + Sync>,
}

/// Pluggable local inference runtime contract.
#[async_trait]
pub trait RuntimeAdapter: Send + Sync {
    /// Unique runtime name matched against [`ModelSpec::engine`].
    fn name(&self) -> &'static str;

    /// Runtime feature flags used by the broker for KV and residency policy.
    fn capabilities(&self) -> AdapterCapabilities;

    /// Estimate bytes required before loading `spec` so the broker can evict
    /// or reject upfront.
    fn estimate_bytes(&self, spec: &ModelSpec, kv_cache_mib: u32) -> u64;

    /// Load the model and return a runtime-owned handle.
    async fn load(&self, spec: &ModelSpec, kv_cache_mib: u32) -> Result<LoadedHandle, String>;

    /// Unload the model and release all RAM/GPU memory.
    async fn unload(&self, handle: &LoadedHandle) -> Result<(), String>;

    /// Current actual memory (CPU + GPU resident) in bytes.
    fn actual_bytes(&self, handle: &LoadedHandle) -> u64 {
        handle
            .pid
            .map(crate::model::host_memory::process_memory_bytes)
            .unwrap_or(0)
    }

    /// Verify that a loaded handle is still healthy.
    async fn is_alive(&self, handle: &LoadedHandle) -> bool;

    /// Execute one inference request against the loaded handle.
    async fn infer(
        &self,
        handle: &LoadedHandle,
        spec: &ModelSpec,
        request: BrokerRequest,
    ) -> Result<BrokerResponse, String>;

    /// Stream incremental chat tokens when the runtime supports native
    /// streaming. Defaults to wrapping [`Self::infer`] in a single-shot stream.
    async fn infer_stream(
        &self,
        handle: &LoadedHandle,
        spec: &ModelSpec,
        request: BrokerRequest,
        tx: tokio::sync::mpsc::Sender<StreamChunk>,
    ) {
        match self.infer(handle, spec, request).await {
            Ok(BrokerResponse::Chat {
                text,
                finish_reason,
                prompt_tokens,
                completion_tokens,
            }) => {
                if !text.is_empty() {
                    let _ = tx.send(StreamChunk::TextDelta { text }).await;
                }
                let _ = tx
                    .send(StreamChunk::Done {
                        finish_reason,
                        prompt_tokens,
                        completion_tokens,
                    })
                    .await;
            }
            Ok(_) => {
                let _ = tx
                    .send(StreamChunk::Error {
                        message: "streaming is only supported for chat requests".into(),
                    })
                    .await;
            }
            Err(message) => {
                let _ = tx.send(StreamChunk::Error { message }).await;
            }
        }
    }
}

/// Registry of available runtime adapters keyed by engine name.
#[derive(Default)]
pub struct AdapterRegistry {
    adapters: HashMap<String, Arc<dyn RuntimeAdapter>>,
}

impl AdapterRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, adapter: Arc<dyn RuntimeAdapter>) {
        self.adapters.insert(adapter.name().to_string(), adapter);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn RuntimeAdapter>> {
        self.adapters.get(name).cloned()
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.adapters.keys().cloned().collect();
        names.sort();
        names
    }
}
