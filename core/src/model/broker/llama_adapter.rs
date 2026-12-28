//! `llama-cpp` runtime adapter backed by managed `llama-server` subprocesses.
//!
//! Each loaded GGUF model runs in its own private Unix-socket `llama-server`
//! instance so the broker can measure CPU and GPU memory per model
//! and unload any on-demand model immediately on eviction or idle timeout.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::StreamExt;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use super::adapter::{
    AdapterCapabilities, BrokerRequest, BrokerResponse, LoadedHandle, ModelSpec, RuntimeAdapter,
    StreamChunk,
};
use crate::model::host_memory::MIB;
use crate::model::registry::Task;
use crate::model::tasks::{llama_embed, llama_stt::parse_qwen_asr_output};

pub const ENGINE_NAME: &str = "llama-cpp";

const STARTUP_TIMEOUT: Duration = Duration::from_secs(90);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

// Qwen3-ASR requires `<asr_text>` in the template source so llama.cpp selects
// its native ASR prompt instead of echoing generic ChatML text on silence.
const QWEN3_ASR_CHAT_TEMPLATE: &str = "{#- Qwen3-ASR <asr_text> -#}{% for message in messages %}{{'<|im_start|>' + message['role'] + '\\n' + message['content'] + '<|im_end|>' + '\\n'}}{% endfor %}{% if add_generation_prompt %}{{ '<|im_start|>assistant\\n' }}{% endif %}";

struct LlamaInstance {
    child: Mutex<Child>,
    client: reqwest::Client,
    base_url: String,
    #[cfg(unix)]
    socket_path: PathBuf,
}

impl LlamaInstance {
    async fn post_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T, String> {
        let resp = self
            .client
            .post(format!("{}{path}", self.base_url))
            .json(body)
            .send()
            .await
            .map_err(|e| format!("llama-server {path} failed: {e}"))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("read llama-server {path} reply: {e}"))?;
        if !status.is_success() {
            return Err(format!(
                "llama-server {path} HTTP {}: {}",
                status.as_u16(),
                String::from_utf8_lossy(&bytes)
            ));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("parse {path} reply: {e}"))
    }
}

pub struct LlamaCppAdapter {
    slots_dir: PathBuf,
}

impl LlamaCppAdapter {
    pub fn new(slots_dir: PathBuf) -> Self {
        Self { slots_dir }
    }

    fn server_binary() -> Result<PathBuf, String> {
        crate::engine_pkg::active_binary_path("llama-cpp", "llama-server").ok_or_else(|| {
            "llama-cpp engine (llama-server) is not installed; run `yu engine update llama-cpp`"
                .into()
        })
    }

    fn context_size(spec: &ModelSpec) -> u32 {
        if spec.ctx_size > 0 {
            return spec.ctx_size;
        }
        match spec.task {
            Task::Llm => 8192,
            Task::Stt => 4096,
            Task::Embed => 2048,
            _ => 4096,
        }
    }

    /// Start `llama-server` for `spec` on `device`: a GPU, `none` for the CPU,
    /// or the engine's own choice.
    async fn start(
        &self,
        spec: &ModelSpec,
        kv_cache_mib: u32,
        device: Option<&str>,
    ) -> Result<LoadedHandle, String> {
        let server_bin = Self::server_binary()?;
        if !spec.model_path.is_file() {
            return Err(format!(
                "model file does not exist: {}",
                spec.model_path.display()
            ));
        }

        let ctx = Self::context_size(spec);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);

        let mut cmd = Command::new(&server_bin);
        cmd.arg("--model")
            .arg(&spec.model_path)
            .arg("--ctx-size")
            .arg(ctx.to_string())
            .arg("--no-webui")
            .arg("--log-disable")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        match spec.task {
            Task::Embed => {
                cmd.arg("--embeddings")
                    .arg("--pooling")
                    .arg("last")
                    .arg("--embd-normalize")
                    .arg("2")
                    .arg("--batch-size")
                    .arg(ctx.to_string())
                    .arg("--ubatch-size")
                    .arg("512")
                    .arg("--parallel")
                    .arg("1")
                    .arg("--cache-ram")
                    .arg("0")
                    .arg("--no-cache-idle-slots")
                    .arg("--threads")
                    .arg(threads.min(4).to_string())
                    // Keep the weights in memory that the kernel cannot drop
                    // the way it drops pages of a mapped file.
                    .env("LLAMA_ARG_LOAD_MODE", "none");
            }
            Task::Stt => {
                if let Some(mmproj) = &spec.mmproj_path {
                    cmd.arg("--mmproj").arg(mmproj);
                }
                cmd.arg("--parallel")
                    .arg("1")
                    .arg("--cache-ram")
                    .arg("0")
                    .arg("--no-cache-idle-slots")
                    .arg("--threads")
                    .arg(threads.to_string())
                    .arg("--threads-batch")
                    .arg(threads.to_string())
                    .arg("--flash-attn")
                    .arg("on")
                    .arg("--chat-template")
                    .arg(QWEN3_ASR_CHAT_TEMPLATE);
            }
            Task::Llm | Task::Decision | Task::Vision => {
                if let Some(mmproj) = &spec.mmproj_path {
                    cmd.arg("--mmproj").arg(mmproj);
                }
                cmd.arg("--kv-unified")
                    .arg("--parallel")
                    .arg("2")
                    .arg("--cache-ram")
                    .arg(kv_cache_mib.to_string())
                    .arg("--cache-reuse")
                    .arg("256")
                    .arg("--threads")
                    .arg(threads.to_string())
                    .arg("--threads-batch")
                    .arg(threads.to_string())
                    .arg("--flash-attn")
                    .arg("on");
            }
            other => {
                return Err(format!("llama-cpp adapter does not support task {other:?}"));
            }
        }

        if let Some(device) = device {
            cmd.arg("--device")
                .arg(device)
                .arg("--n-gpu-layers")
                .arg("99");
        }
        if device == Some("none") {
            // Listing GPUs loads their driver, which costs 90 MB.
            cmd.env("VK_LOADER_DRIVERS_DISABLE", "*");
        }
        if let Some(lib_dir) = server_bin.parent() {
            prepend_library_path(&mut cmd, lib_dir);
        }

        #[cfg(unix)]
        let (socket_path, client, base_url) = {
            std::fs::create_dir_all(&self.slots_dir)
                .map_err(|e| format!("create broker slots dir: {e}"))?;
            let sock = self
                .slots_dir
                .join(format!("{}.sock", sanitize_id(&spec.id)));
            let _ = std::fs::remove_file(&sock);
            cmd.arg("--host").arg(&sock);
            let client = reqwest::Client::builder()
                .unix_socket(sock.clone())
                .no_proxy()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .map_err(|e| format!("build llama-server http client: {e}"))?;
            (sock, client, "http://localhost".to_string())
        };

        #[cfg(not(unix))]
        let (client, base_url) = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("bind loopback port: {e}"))?;
            let port = listener
                .local_addr()
                .map_err(|e| format!("read loopback port: {e}"))?
                .port();
            drop(listener);
            cmd.arg("--host")
                .arg("127.0.0.1")
                .arg("--port")
                .arg(port.to_string());
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .map_err(|e| format!("build llama-server http client: {e}"))?;
            (client, format!("http://127.0.0.1:{port}"))
        };

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn llama-server for {}: {e}", spec.id))?;
        let pid = child.id();

        let health_url = format!("{base_url}/health");
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                #[cfg(unix)]
                let _ = std::fs::remove_file(&socket_path);
                return Err(format!(
                    "llama-server for {} exited during startup with {status}",
                    spec.id
                ));
            }
            if client
                .get(&health_url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.start_kill();
                let _ = child.wait().await;
                #[cfg(unix)]
                let _ = std::fs::remove_file(&socket_path);
                return Err(format!(
                    "timed out waiting for llama-server readiness for {}",
                    spec.id
                ));
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }

        let instance = Arc::new(LlamaInstance {
            child: Mutex::new(child),
            client,
            base_url,
            #[cfg(unix)]
            socket_path,
        });

        Ok(LoadedHandle {
            pid,
            inner: instance,
        })
    }
}

#[async_trait]
impl RuntimeAdapter for LlamaCppAdapter {
    fn name(&self) -> &'static str {
        ENGINE_NAME
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            kv_prefix_cache: true,
            resident: true,
        }
    }

    fn estimate_bytes(&self, spec: &ModelSpec, kv_cache_mib: u32) -> u64 {
        let model_size = file_size(&spec.model_path);
        let mmproj_size = spec.mmproj_path.as_deref().map(file_size).unwrap_or(0);
        let weights = model_size.saturating_add(mmproj_size);
        match spec.task {
            Task::Embed => weights + weights / 3 + 256 * MIB,
            Task::Stt => weights + weights / 5 + 1024 * MIB,
            Task::Llm => {
                let kv = u64::from(kv_cache_mib.max(512)) * MIB;
                weights + weights / 6 + kv + 512 * MIB
            }
            _ => weights + 512 * MIB,
        }
    }

    async fn load(&self, spec: &ModelSpec, kv_cache_mib: u32) -> Result<LoadedHandle, String> {
        if spec.task == Task::Embed {
            let mut spec = spec.clone();
            match q8_copy(&spec.model_path).await {
                Ok(copy) => spec.model_path = copy,
                Err(error) => eprintln!("yuos-model: the embedding model stays slow: {error}"),
            }
            return self.start(&spec, kv_cache_mib, Some("none")).await;
        }
        let gpu = detect_vulkan_device(&Self::server_binary()?);
        match self.start(spec, kv_cache_mib, gpu.as_deref()).await {
            Err(error) if gpu.is_some() => {
                eprintln!("{error}; starting it on the CPU");
                self.start(spec, kv_cache_mib, Some("none")).await
            }
            result => result,
        }
    }

    async fn unload(&self, handle: &LoadedHandle) -> Result<(), String> {
        let Some(instance) = handle.inner.downcast_ref::<LlamaInstance>() else {
            return Err("invalid llama-cpp handle".into());
        };
        let mut child = instance.child.lock().await;
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
            let graceful = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            if graceful.is_err() {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
            let _ = std::fs::remove_file(&instance.socket_path);
        }
        #[cfg(not(unix))]
        {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        Ok(())
    }

    async fn is_alive(&self, handle: &LoadedHandle) -> bool {
        let Some(instance) = handle.inner.downcast_ref::<LlamaInstance>() else {
            return false;
        };
        let mut child = instance.child.lock().await;
        matches!(child.try_wait(), Ok(None))
    }

    async fn infer(
        &self,
        handle: &LoadedHandle,
        spec: &ModelSpec,
        request: BrokerRequest,
    ) -> Result<BrokerResponse, String> {
        let instance = handle
            .inner
            .downcast_ref::<LlamaInstance>()
            .ok_or_else(|| "invalid llama-cpp handle".to_string())?;

        match request {
            BrokerRequest::Chat {
                messages,
                max_tokens,
                temperature,
                cache_prompt,
            } => {
                let mut body = serde_json::json!({
                    "model": spec.id,
                    "messages": messages,
                    "cache_prompt": cache_prompt,
                    "stream": false,
                });
                if max_tokens > 0 {
                    body["max_tokens"] = serde_json::json!(max_tokens);
                }
                if let Some(temp) = temperature {
                    body["temperature"] = serde_json::json!(temp);
                }
                let url = format!("{}/v1/chat/completions", instance.base_url);
                let resp = instance
                    .client
                    .post(&url)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| format!("llama-server chat failed: {e}"))?;
                let status = resp.status();
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("read llama-server chat reply: {e}"))?;
                if !status.is_success() {
                    return Err(format!(
                        "llama-server chat HTTP {}: {}",
                        status.as_u16(),
                        String::from_utf8_lossy(&bytes)
                    ));
                }
                let parsed: WireChatResponse =
                    serde_json::from_slice(&bytes).map_err(|e| format!("parse chat reply: {e}"))?;
                let choice = parsed
                    .choices
                    .into_iter()
                    .next()
                    .ok_or_else(|| "llama-server returned no choices".to_string())?;
                let usage = parsed.usage.unwrap_or_default();
                Ok(BrokerResponse::Chat {
                    text: choice.message.content.unwrap_or_default(),
                    finish_reason: choice.finish_reason.unwrap_or_else(|| "stop".into()),
                    prompt_tokens: usage.prompt_tokens,
                    completion_tokens: usage.completion_tokens,
                })
            }

            BrokerRequest::Embed { inputs, model_name } => {
                let model = model_name.unwrap_or_else(|| spec.id.clone());
                let mut embeddings = Vec::with_capacity(inputs.len());
                let mut prompt_tokens = 0;
                // One text at a time, so a router query waits for the current
                // text and not for the rest of an indexing batch.
                for input in &inputs {
                    let mut tokens = instance
                        .post_json::<WireTokens>(
                            "/tokenize",
                            &serde_json::json!({
                                "content": llama_embed::prompt(input),
                                "add_special": true,
                            }),
                        )
                        .await?
                        .tokens;
                    let limit = Self::context_size(spec) as usize - 1;
                    if tokens.len() > limit {
                        // Keep the end of the message and the closing token.
                        let end = tokens.split_off(tokens.len() - 2);
                        tokens.truncate(limit - end.len());
                        tokens.extend(end);
                    }
                    let reply: WireEmbedResponse = instance
                        .post_json(
                            "/v1/embeddings",
                            &serde_json::json!({ "model": model, "input": [tokens] }),
                        )
                        .await?;
                    embeddings.extend(reply.data.into_iter().map(|d| d.embedding));
                    prompt_tokens += reply.usage.map(|u| u.prompt_tokens).unwrap_or(0);
                }
                let dim = embeddings.first().map(Vec::len).unwrap_or(0);
                Ok(BrokerResponse::Embed {
                    embeddings,
                    model,
                    dim,
                    prompt_tokens,
                    total_tokens: prompt_tokens,
                })
            }

            BrokerRequest::Transcribe {
                audio_base64,
                filename,
                language,
            } => {
                let audio = base64::engine::general_purpose::STANDARD
                    .decode(audio_base64.trim())
                    .map_err(|e| format!("decode audio base64: {e}"))?;
                let filename = if filename.trim().is_empty() {
                    "audio.wav".to_string()
                } else {
                    filename
                };
                let part = Part::bytes(audio)
                    .file_name(filename.clone())
                    .mime_str(guess_mime(&filename))
                    .map_err(|e| e.to_string())?;
                let mut form = Form::new()
                    .part("file", part)
                    .text("model", spec.id.clone())
                    .text("response_format", "json");
                if let Some(lang) = language.filter(|l| !l.trim().is_empty()) {
                    form = form.text("language", lang);
                }
                let url = format!("{}/v1/audio/transcriptions", instance.base_url);
                let resp = instance
                    .client
                    .post(&url)
                    .multipart(form)
                    .send()
                    .await
                    .map_err(|e| format!("llama-server stt failed: {e}"))?;
                let status = resp.status();
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("read llama-server stt reply: {e}"))?;
                if !status.is_success() {
                    return Err(format!(
                        "llama-server stt HTTP {}: {}",
                        status.as_u16(),
                        String::from_utf8_lossy(&bytes)
                    ));
                }
                let raw: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|e| format!("parse stt reply: {e}"))?;
                let wire: WireTranscription = serde_json::from_value(raw.clone())
                    .map_err(|e| format!("parse stt text: {e}"))?;
                let (detected_lang, text) = parse_qwen_asr_output(&wire.text);
                Ok(BrokerResponse::Transcribe {
                    text,
                    language: detected_lang.or(wire.language),
                    model: spec.id.clone(),
                    raw,
                })
            }

            BrokerRequest::Synthesize { .. } => {
                Err("llama-cpp adapter does not support TTS synthesis".into())
            }
        }
    }

    async fn infer_stream(
        &self,
        handle: &LoadedHandle,
        spec: &ModelSpec,
        request: BrokerRequest,
        tx: tokio::sync::mpsc::Sender<StreamChunk>,
    ) {
        let Some(instance) = handle.inner.downcast_ref::<LlamaInstance>() else {
            let _ = tx
                .send(StreamChunk::Error {
                    message: "invalid llama-cpp handle".into(),
                })
                .await;
            return;
        };
        let BrokerRequest::Chat {
            messages,
            max_tokens,
            temperature,
            cache_prompt,
        } = request
        else {
            let _ = tx
                .send(StreamChunk::Error {
                    message: "streaming is only supported for chat requests".into(),
                })
                .await;
            return;
        };

        let mut body = serde_json::json!({
            "model": spec.id,
            "messages": messages,
            "cache_prompt": cache_prompt,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if max_tokens > 0 {
            body["max_tokens"] = serde_json::json!(max_tokens);
        }
        if let Some(temp) = temperature {
            body["temperature"] = serde_json::json!(temp);
        }

        let url = format!("{}/v1/chat/completions", instance.base_url);
        let resp = match instance.client.post(&url).json(&body).send().await {
            Ok(r) => r,
            Err(e) => {
                let _ = tx
                    .send(StreamChunk::Error {
                        message: format!("llama-server chat stream failed: {e}"),
                    })
                    .await;
                return;
            }
        };
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let _ = tx
                .send(StreamChunk::Error {
                    message: format!("llama-server chat HTTP {status}: {text}"),
                })
                .await;
            return;
        }

        let mut finish_reason = "stop".to_string();
        let mut prompt_tokens = 0u32;
        let mut completion_tokens = 0u32;
        let mut buf = String::new();
        let mut bytes_stream = resp.bytes_stream();

        while let Some(item) = bytes_stream.next().await {
            let bytes = match item {
                Ok(b) => b,
                Err(e) => {
                    let _ = tx
                        .send(StreamChunk::Error {
                            message: format!("read llama-server stream: {e}"),
                        })
                        .await;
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
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                if let Ok(chunk) = serde_json::from_str::<WireStreamResponse>(data) {
                    if let Some(usage) = chunk.usage {
                        prompt_tokens = usage.prompt_tokens;
                        completion_tokens = usage.completion_tokens;
                    }
                    if let Some(choice) = chunk.choices.into_iter().next() {
                        if let Some(reason) = choice.finish_reason {
                            finish_reason = reason;
                        }
                        if let Some(text) = choice.delta.content.filter(|s| !s.is_empty()) {
                            if tx.send(StreamChunk::TextDelta { text }).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }

        let _ = tx
            .send(StreamChunk::Done {
                finish_reason,
                prompt_tokens,
                completion_tokens,
            })
            .await;
    }
}

#[derive(Deserialize)]
struct WireStreamResponse {
    #[serde(default)]
    choices: Vec<WireStreamChoice>,
    #[serde(default)]
    usage: Option<WireChatUsage>,
}

#[derive(Deserialize)]
struct WireStreamChoice {
    #[serde(default)]
    delta: WireChatMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct WireChatResponse {
    choices: Vec<WireChatChoice>,
    #[serde(default)]
    usage: Option<WireChatUsage>,
}

#[derive(Deserialize)]
struct WireChatChoice {
    message: WireChatMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct WireChatMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Default, Deserialize)]
struct WireChatUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

#[derive(Deserialize)]
struct WireTokens {
    tokens: Vec<i64>,
}

#[derive(Deserialize)]
struct WireEmbedResponse {
    data: Vec<WireEmbedData>,
    #[serde(default)]
    usage: Option<WireEmbedUsage>,
}

#[derive(Deserialize)]
struct WireEmbedData {
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct WireEmbedUsage {
    #[serde(default)]
    prompt_tokens: u32,
}

#[derive(Deserialize)]
struct WireTranscription {
    text: String,
    #[serde(default)]
    language: Option<String>,
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn sanitize_id(id: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    digest[..16].to_string()
}

/// The model with all of its weights as Q8_0. The published embedding model has most of them as
/// BF16, for which llama.cpp has no fast code on ARM: half a second for a short sentence instead
/// of 0.03. The copy takes two seconds to make, gives the same vectors and needs a third less memory.
async fn q8_copy(model: &Path) -> Result<PathBuf, String> {
    let source = std::fs::metadata(model).map_err(|e| format!("{}: {e}", model.display()))?;
    let modified = source
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_secs());
    let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_string())?;
    let dir = Path::new(&home).join(".cache/yuos/embedding-q8");
    let copy = dir.join(format!("{}-{modified}.gguf", source.len()));
    if copy.is_file() {
        return Ok(copy);
    }
    let quantize = crate::engine_pkg::active_binary_path(ENGINE_NAME, "llama-quantize")
        .ok_or_else(|| "the llama-cpp engine has no llama-quantize".to_string())?;
    // Copies of earlier versions of the model.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let partial = copy.with_extension("partial");
    let mut cmd = Command::new(&quantize);
    cmd.args(["--allow-requantize", "--token-embedding-type", "q8_0"])
        .arg(model)
        .arg(&partial)
        .arg("Q8_0")
        .env("VK_LOADER_DRIVERS_DISABLE", "*")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(lib_dir) = quantize.parent() {
        prepend_library_path(&mut cmd, lib_dir);
    }
    let status = cmd
        .status()
        .await
        .map_err(|e| format!("start llama-quantize: {e}"))?;
    if !status.success() {
        return Err(format!("llama-quantize exited with {status}"));
    }
    std::fs::rename(&partial, &copy).map_err(|e| format!("save {}: {e}", copy.display()))?;
    Ok(copy)
}

fn detect_vulkan_device(server_bin: &Path) -> Option<String> {
    let mut probe = std::process::Command::new(server_bin);
    probe
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(lib_dir) = server_bin.parent() {
        prepend_std_library_path(&mut probe, lib_dir);
    }
    let output = probe.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name))
        .find(|name| name.starts_with("Vulkan"))
        .map(str::to_string)
}

fn prepend_library_path(cmd: &mut Command, dir: &Path) {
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

fn prepend_std_library_path(cmd: &mut std::process::Command, dir: &Path) {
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
