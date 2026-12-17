//! Local llama.cpp provider — speaks the agent's `Provider` trait, drives
//! a `crate::model::engines::llama_cpp::LlamaEngine` underneath.
//!
//! Compiled unconditionally. Engine availability is decided at runtime
//! based on whether `yu engine` has installed an active llama-cpp
//! version. When no engine is installed the provider's
//! `is_configured()` returns false and `chat()` returns a clear
//! `LlmError::NotConfigured` pointing at `yu engine update llama-cpp`.
//!
//! The model identifier the provider receives doubles as the GGUF file
//! path. The expected formats are:
//!
//!   - bare path: `/var/lib/yuos/models/llama3-8b/v1/model.gguf`
//!   - `llama_local:` prefix: `llama_local:/path/to/model.gguf`
//!
//! Both forms are accepted to keep CLI ergonomics flexible — `yu agent
//! ask --provider llama_local --model /path/to.gguf` or the prefix form.

use async_trait::async_trait;
use futures_util::stream::{self, BoxStream, StreamExt};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::agent::llm::{
    ChatRequest, ChatResponse, ContentBlock, EngineInfo, FinishReason, LlmError, Provider, Result,
    StreamEvent, Usage,
};
use crate::config::AgentConfig;
use crate::model::engines::llama_cpp::{self as llama_engine, LlamaConfig, LlamaEngine};

pub const PROVIDER_NAME: &str = "llama_local";

/// Strip the optional `llama_local:` prefix from a model spec.
fn extract_model_path(model: &str) -> PathBuf {
    PathBuf::from(model.strip_prefix("llama_local:").unwrap_or(model))
}

pub struct LlamaLocalProvider {
    /// What the user passed in — kept for `name()` / status output.
    model_spec: String,
    cfg: LlamaConfig,
    /// Lazily constructed: the actual engine. None until first chat call
    /// (or until something forces eager init). We keep it lazy because
    /// loading a model is expensive and `yu agent status` should not
    /// trigger it.
    engine: tokio::sync::Mutex<Option<Arc<LlamaEngine>>>,
    /// Captured once the engine is first loaded successfully. Read by
    /// the sync `Provider::engine_info()` impl, which can't take an
    /// async mutex. `OnceLock` (sync) avoids needing `block_on` in
    /// the audit path.
    loaded_info: OnceLock<EngineInfo>,
}

// Methods are reached via `dyn Provider` from the runtime when the agent's
// configured provider is `llama_local`; the binary build with the default
// (mock) provider can't see those call sites, so suppress the warnings.
#[allow(dead_code)]
impl LlamaLocalProvider {
    pub fn new(model: &str, agent_cfg: &AgentConfig) -> Self {
        let path = extract_model_path(model);
        let cfg = LlamaConfig {
            model_path: path,
            n_ctx: 0,
            n_threads: 0,
            n_gpu_layers: 0,
            max_tokens: if agent_cfg.max_tokens == 0 { 16_384 } else { agent_cfg.max_tokens },
            temperature: agent_cfg.temperature,
        };
        Self {
            model_spec: model.to_string(),
            cfg,
            engine: tokio::sync::Mutex::new(None),
            loaded_info: OnceLock::new(),
        }
    }

    /// Validate both the engine runtime is installed AND the model
    /// file exists. Cheap — no library load, no FFI calls.
    fn config_is_usable(&self) -> bool {
        (llama_engine::is_server_installed() || llama_engine::is_installed())
            && llama_engine::model_path_is_usable(&self.cfg.model_path)
    }

    async fn ensure_engine(&self) -> Result<Arc<LlamaEngine>> {
        let mut slot = self.engine.lock().await;
        if let Some(eng) = slot.as_ref() {
            return Ok(eng.clone());
        }

        if !llama_engine::is_installed() {
            return Err(LlmError::NotConfigured(
                "llama_local provider: no llama-cpp engine installed. \
                 Run `yu engine update llama-cpp` to download the latest \
                 prebuilt release, or `yu engine install llama-cpp@<ver> \
                 --from <archive>` for an offline install."
                    .into(),
            ));
        }

        let cfg = self.cfg.clone();
        // Engine construction loads the dynamic library on first call,
        // which can take a moment (few ms to a few hundred ms on
        // Windows with CUDA bits). Push to the blocking pool.
        let engine = tokio::task::spawn_blocking(move || LlamaEngine::new(cfg))
            .await
            .map_err(|e| LlmError::Internal(format!("spawn_blocking join failed: {e}")))?
            .map_err(|e| LlmError::NotConfigured(format!("llama_cpp engine: {e}")))?;
        // Capture the version that ACTUALLY loaded for the audit
        // trail. The engine_pkg registry can race with this loaded
        // singleton (e.g. `yu engine activate <new>` after the
        // daemon is up — the new version doesn't take effect until
        // restart). Reading from the runtime is the truth.
        if let Some(version) = engine.engine_version() {
            let _ = self.loaded_info.set(EngineInfo {
                name: llama_engine::PKG_ENGINE_NAME.to_string(),
                version,
            });
        }
        let arc = Arc::new(engine);
        *slot = Some(arc.clone());
        Ok(arc)
    }
}

#[async_trait]
impl Provider for LlamaLocalProvider {
    fn name(&self) -> &str {
        PROVIDER_NAME
    }

    fn supported_models(&self) -> Vec<String> {
        // Local models are arbitrary GGUF files — we report the configured
        // spec so `yu agent status` shows what's wired without pretending
        // to enumerate the filesystem.
        vec![self.model_spec.clone()]
    }

    fn is_configured(&self) -> bool {
        self.config_is_usable()
    }

    fn engine_info(&self) -> Option<EngineInfo> {
        self.loaded_info.get().cloned()
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        #[cfg(unix)]
        if crate::model::ipc::should_use_broker() && llama_engine::is_server_installed() {
            use crate::model::broker::adapter::{
                BrokerRequest, BrokerResponse, ChatMessage, ModelSpec, Priority,
            };

            let mut messages = Vec::new();
            if let Some(sys) = request.system.as_deref().filter(|s| !s.is_empty()) {
                messages.push(ChatMessage {
                    role: "system".into(),
                    content: sys.to_string(),
                });
            }
            for msg in &request.messages {
                let role = match msg.role {
                    crate::agent::llm::Role::System => "system",
                    crate::agent::llm::Role::User => "user",
                    crate::agent::llm::Role::Assistant => "assistant",
                    crate::agent::llm::Role::Tool => "tool",
                };
                let text = msg
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        ContentBlock::ToolResult { content, .. } => Some(content.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                messages.push(ChatMessage {
                    role: role.into(),
                    content: text,
                });
            }

            let spec = ModelSpec {
                id: format!("llm:{}", self.cfg.model_path.display()),
                task: crate::model::registry::Task::Llm,
                engine: crate::model::broker::llama_adapter::ENGINE_NAME.into(),
                model_path: self.cfg.model_path.clone(),
                mmproj_path: None,
                ctx_size: self.cfg.n_ctx,
                idle_timeout_secs: 600,
            };

            let resp = crate::model::ipc::infer(
                spec,
                Priority::Interactive,
                BrokerRequest::Chat {
                    messages,
                    max_tokens: request.max_tokens.unwrap_or(self.cfg.max_tokens),
                    temperature: request.temperature.or(Some(self.cfg.temperature)),
                    cache_prompt: true,
                },
                std::time::Duration::from_secs(300),
            )
            .await
            .map_err(LlmError::Internal)?;

            if let BrokerResponse::Chat {
                text,
                finish_reason,
                prompt_tokens,
                completion_tokens,
            } = resp
            {
                return Ok(ChatResponse {
                    model: self.model_spec.clone(),
                    content: vec![ContentBlock::Text { text }],
                    tool_calls: Vec::new(),
                    finish_reason: match finish_reason.as_str() {
                        "stop" => FinishReason::Stop,
                        "length" => FinishReason::Length,
                        _ => FinishReason::Other,
                    },
                    usage: Usage {
                        input_tokens: prompt_tokens,
                        output_tokens: completion_tokens,
                        ..Default::default()
                    },
                });
            }
            return Err(LlmError::Internal(
                "unexpected broker response for local chat".into(),
            ));
        }

        let engine = self.ensure_engine().await?;

        let prompt =
            llama_engine::render_messages_as_prompt(request.system.as_deref(), &request.messages);

        // Engine.generate is the Phase 0.5 boundary: returns a clear
        // "pending" error when the decode loop hasn't been wired yet.
        match engine.generate(&prompt).await {
            Ok(gen) => Ok(ChatResponse {
                model: self.model_spec.clone(),
                content: vec![ContentBlock::Text { text: gen.text }],
                tool_calls: Vec::new(),
                finish_reason: match gen.stop_reason {
                    llama_engine::StopReason::Eos => FinishReason::Stop,
                    llama_engine::StopReason::MaxTokens => FinishReason::Length,
                    llama_engine::StopReason::StopSequence => FinishReason::Stop,
                    llama_engine::StopReason::Other => FinishReason::Other,
                },
                usage: Usage {
                    input_tokens: gen.prompt_tokens,
                    output_tokens: gen.completion_tokens,
                    ..Default::default()
                },
            }),
            Err(e) => Err(LlmError::Internal(format!("llama_cpp engine: {e}"))),
        }
    }

    async fn chat_stream(
        &self,
        request: ChatRequest,
    ) -> Result<BoxStream<'static, Result<StreamEvent>>> {
        #[cfg(unix)]
        if crate::model::ipc::should_use_broker() && llama_engine::is_server_installed() {
            use crate::model::broker::adapter::{
                BrokerRequest, ChatMessage, ModelSpec, Priority, StreamChunk,
            };

            let mut messages = Vec::new();
            if let Some(sys) = request.system.as_deref().filter(|s| !s.is_empty()) {
                messages.push(ChatMessage {
                    role: "system".into(),
                    content: sys.to_string(),
                });
            }
            for msg in &request.messages {
                let role = match msg.role {
                    crate::agent::llm::Role::System => "system",
                    crate::agent::llm::Role::User => "user",
                    crate::agent::llm::Role::Assistant => "assistant",
                    crate::agent::llm::Role::Tool => "tool",
                };
                let text = msg
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        ContentBlock::ToolResult { content, .. } => Some(content.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                messages.push(ChatMessage {
                    role: role.into(),
                    content: text,
                });
            }

            let spec = ModelSpec {
                id: format!("llm:{}", self.cfg.model_path.display()),
                task: crate::model::registry::Task::Llm,
                engine: crate::model::broker::llama_adapter::ENGINE_NAME.into(),
                model_path: self.cfg.model_path.clone(),
                mmproj_path: None,
                ctx_size: self.cfg.n_ctx,
                idle_timeout_secs: 600,
            };

            let chunks = crate::model::ipc::infer_stream(
                spec,
                Priority::Interactive,
                BrokerRequest::Chat {
                    messages,
                    max_tokens: request.max_tokens.unwrap_or(self.cfg.max_tokens),
                    temperature: request.temperature.or(Some(self.cfg.temperature)),
                    cache_prompt: true,
                },
                std::time::Duration::from_secs(300),
            )
            .await
            .map_err(LlmError::Internal)?;

            let events = chunks.map(|item| match item {
                Ok(StreamChunk::TextDelta { text }) => Ok(StreamEvent::TextDelta { text }),
                Ok(StreamChunk::Done {
                    finish_reason,
                    prompt_tokens,
                    completion_tokens,
                }) => Ok(StreamEvent::Done {
                    finish: match finish_reason.as_str() {
                        "stop" => FinishReason::Stop,
                        "length" => FinishReason::Length,
                        _ => FinishReason::Other,
                    },
                    usage: Usage {
                        input_tokens: prompt_tokens,
                        output_tokens: completion_tokens,
                        ..Default::default()
                    },
                }),
                Ok(StreamChunk::Error { message }) => Err(LlmError::Internal(message)),
                Err(message) => Err(LlmError::Internal(message)),
            });
            return Ok(events.boxed());
        }

        // Fallback single-shot stream for tests / non-broker builds.
        let response = self.chat(request).await?;
        let finish = response.finish_reason;
        let usage = response.usage.clone();
        let events: Vec<std::result::Result<StreamEvent, LlmError>> = vec![
            Ok(StreamEvent::Message(response)),
            Ok(StreamEvent::Done { finish, usage }),
        ];
        Ok(stream::iter(events).boxed())
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/llm/providers/llama_local.rs"
    ));
}
