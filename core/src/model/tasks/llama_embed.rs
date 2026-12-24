//! Local Qwen3-Embedding-0.6B inference via `llama.cpp` (`llama-server`).
//!
//! Every caller shares the one instance that the Model Broker keeps loaded.
//! Only isolated configurations, which do not use the broker, spawn their own
//! private `llama-server`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Deserialize;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::model::broker::adapter::ModelSpec;
use yuos_embed::{EmbedError, EmbedRequest, EmbedResponse, EmbedUsage, Embedder};

/// Canonical model name reported in [`EmbedResponse::model`] and used as the
/// `SemanticStore` corpus stickiness key.
pub const MODEL_NAME: &str = "Qwen3-Embedding-0.6B";

/// Default GGUF filename in `<models_dir>/qwen3-embedding-0.6b/v1/`.
pub const DEFAULT_MODEL_FILE: &str = "Qwen3-Embedding-0.6B-Q8_0.gguf";

/// Canonical hidden size for Qwen3-Embedding-0.6B.
pub const HIDDEN_SIZE: usize = 1024;

/// The context sets most of the resident memory: 0.9 GB with 2048 tokens and
/// 1.6 GB with 8192. Longer text is embedded by its beginning.
const BROKER_CONTEXT_TOKENS: u32 = 2048;
const DEFAULT_MAX_TOKENS: usize = 8192;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Covers one indexed text ahead in the queue, or reloading a crashed server.
const ROUTER_TIMEOUT: Duration = Duration::from_secs(3);

struct ServerProcess {
    child: Child,
    client: reqwest::Client,
    base_url: String,
    #[cfg(unix)]
    _socket_dir: tempfile::TempDir,
}

impl ServerProcess {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Local GGUF embedder backed by the managed `llama-cpp` engine's `llama-server`.
pub struct LlamaEmbedder {
    server: Mutex<Option<ServerProcess>>,
    model_path: PathBuf,
    model_name: String,
    max_input_tokens: usize,
}

impl LlamaEmbedder {
    pub fn new(model_path: impl Into<PathBuf>) -> Self {
        Self {
            server: Mutex::new(None),
            model_path: model_path.into(),
            model_name: MODEL_NAME.to_string(),
            max_input_tokens: DEFAULT_MAX_TOKENS,
        }
    }

    pub fn default_model_dir() -> PathBuf {
        let user = crate::model::paths::user_model_version_dir("qwen3-embedding-0.6b", "v1");
        let configured = crate::model::paths::model_version_dir("qwen3-embedding-0.6b", "v1");
        if !crate::paths::uses_shared_user_stores() {
            // System Agent workers run with the daemon data root, while the
            // owner's downloaded models live in the owner's own store.
            if find_gguf_file(&configured).is_err() && find_gguf_file(&user).is_ok() {
                return user;
            }
            return configured;
        }
        if find_gguf_file(&user).is_ok() {
            return user;
        }
        if configured != user && find_gguf_file(&configured).is_ok() {
            return configured;
        }
        #[cfg(unix)]
        {
            let sys = PathBuf::from("/var/lib/yuos/models/qwen3-embedding-0.6b/v1");
            if find_gguf_file(&sys).is_ok() {
                return sys;
            }
        }
        user
    }

    pub fn with_max_input_tokens(mut self, maximum: usize) -> Result<Self, EmbedError> {
        if maximum == 0 || maximum > DEFAULT_MAX_TOKENS {
            return Err(EmbedError::InvalidInput(
                "local embedding token ceiling is outside the model limit".into(),
            ));
        }
        self.max_input_tokens = maximum;
        Ok(self)
    }

    fn resolve_gguf_file(&self) -> Result<PathBuf, EmbedError> {
        find_gguf_file(&self.model_path).map_err(|_| EmbedError::NotConfigured)
    }

    async fn start_server(&self) -> Result<ServerProcess, EmbedError> {
        let model_file = self.resolve_gguf_file()?;
        let server_bin = crate::engine_pkg::active_binary_path("llama-cpp", "llama-server")
            .ok_or_else(|| EmbedError::Provider {
                status: 500,
                message: "llama-cpp engine is not installed; run `yu engine update llama-cpp`"
                    .into(),
            })?;

        let ctx = self.max_input_tokens.to_string();
        let mut cmd = Command::new(&server_bin);
        cmd.arg("--model")
            .arg(&model_file)
            .arg("--embeddings")
            .arg("--pooling")
            .arg("last")
            .arg("--embd-normalize")
            .arg("2")
            .arg("--ctx-size")
            .arg(&ctx)
            .arg("--parallel")
            .arg("1")
            .arg("--cache-ram")
            .arg("0")
            .arg("--no-cache-idle-slots")
            .arg("--device")
            .arg("none")
            .arg("--n-gpu-layers")
            .arg("0")
            .arg("--threads")
            .arg("4")
            .arg("--batch-size")
            .arg(&ctx)
            .arg("--ubatch-size")
            .arg(&ctx)
            .arg("--no-webui")
            .arg("--log-disable")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        if let Some(lib_dir) = server_bin.parent() {
            prepend_library_path(&mut cmd, lib_dir);
        }

        #[cfg(unix)]
        let (socket_dir, client, base_url) = {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::Builder::new()
                .prefix("yuos-llama-embed-")
                .tempdir()
                .map_err(|e| EmbedError::Transport(format!("create socket dir: {e}")))?;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
                .map_err(|e| EmbedError::Transport(format!("chmod socket dir: {e}")))?;
            let sock = dir.path().join("embed.sock");
            cmd.arg("--host").arg(&sock);
            #[cfg(target_os = "linux")]
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0);
                    Ok(())
                });
            }
            let client = reqwest::Client::builder()
                .unix_socket(sock)
                .no_proxy()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .map_err(|e| EmbedError::Transport(format!("init http client: {e}")))?;
            (dir, client, "http://localhost".to_string())
        };

        #[cfg(not(unix))]
        let (client, base_url) = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|e| EmbedError::Transport(format!("allocate local port: {e}")))?;
            let port = listener
                .local_addr()
                .map_err(|e| EmbedError::Transport(format!("read local port: {e}")))?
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
                .map_err(|e| EmbedError::Transport(format!("init http client: {e}")))?;
            (client, format!("http://127.0.0.1:{port}"))
        };

        let mut child = cmd
            .spawn()
            .map_err(|e| EmbedError::Transport(format!("start llama-server: {e}")))?;

        let health_url = format!("{base_url}/health");
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|e| EmbedError::Transport(format!("poll llama-server: {e}")))?
            {
                return Err(EmbedError::Provider {
                    status: 500,
                    message: format!("llama-server exited during startup ({status})"),
                });
            }
            if let Ok(resp) = client.get(&health_url).send().await {
                if resp.status().is_success() {
                    break;
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(EmbedError::Transport(
                    "timed out waiting for llama-server readiness".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        Ok(ServerProcess {
            child,
            client,
            base_url,
            #[cfg(unix)]
            _socket_dir: socket_dir,
        })
    }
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

fn find_gguf_file(path: &Path) -> Result<PathBuf, String> {
    if !path.exists() {
        return Err(format!(
            "model dir does not exist: {} (run `yu model import <model.gguf> --as qwen3-embedding-0.6b --task embed`)",
            path.display()
        ));
    }
    if path.is_file() {
        if path.extension().and_then(|e| e.to_str()) == Some("gguf") {
            return Ok(path.to_path_buf());
        }
        return Err(format!(
            "model file is not a .gguf file: {}",
            path.display()
        ));
    }
    let preferred = path.join(DEFAULT_MODEL_FILE);
    if preferred.is_file() {
        return Ok(preferred);
    }
    let mut ggufs: Vec<PathBuf> = std::fs::read_dir(path)
        .map_err(|e| format!("read model dir {}: {e}", path.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("gguf"))
        .collect();
    ggufs.sort();
    ggufs.into_iter().next().ok_or_else(|| {
        format!(
            "{} contains no .gguf model file — install {} or run `yu model import <model.gguf> --as qwen3-embedding-0.6b --task embed`",
            path.display(),
            DEFAULT_MODEL_FILE
        )
    })
}

#[derive(Debug, Deserialize)]
struct WireEmbedResponse {
    data: Vec<WireEmbedDatum>,
    usage: Option<WireUsage>,
}

#[derive(Debug, Deserialize)]
struct WireEmbedDatum {
    embedding: Vec<f32>,
    #[serde(default)]
    index: u32,
}

#[derive(Debug, Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    total_tokens: u32,
}

#[async_trait]
impl Embedder for LlamaEmbedder {
    fn name(&self) -> &str {
        "qwen3-local"
    }

    fn model(&self) -> &str {
        &self.model_name
    }

    fn is_configured(&self) -> bool {
        find_gguf_file(&self.model_path).is_ok()
            && crate::model::engines::llama_cpp::is_server_installed()
    }

    async fn embed(&self, request: EmbedRequest) -> Result<EmbedResponse, EmbedError> {
        if request.inputs.is_empty() {
            return Err(EmbedError::InvalidInput(
                "embed request has no inputs".into(),
            ));
        }
        if request.inputs.iter().any(|s| s.is_empty()) {
            return Err(EmbedError::InvalidInput("empty input".into()));
        }

        // Bulk calls run at Background priority so voice and interactive chat
        // are never starved.
        #[cfg(unix)]
        if crate::model::ipc::should_use_broker() {
            use crate::model::broker::adapter::{BrokerRequest, BrokerResponse, Priority};

            let spec = broker_spec(self.resolve_gguf_file()?);
            let priority = if request.inputs.len() <= 1 {
                Priority::Interactive
            } else {
                Priority::Background
            };
            let resp = crate::model::ipc::infer(
                spec,
                priority,
                BrokerRequest::Embed {
                    inputs: request.inputs.clone(),
                    model_name: Some(self.model_name.clone()),
                },
                REQUEST_TIMEOUT,
            )
            .await
            .map_err(EmbedError::Transport)?;
            if let BrokerResponse::Embed {
                embeddings,
                model,
                dim,
                prompt_tokens,
                total_tokens,
            } = resp
            {
                if embeddings.len() != request.inputs.len() {
                    return Err(EmbedError::Parse(format!(
                        "expected {} embeddings, got {}",
                        request.inputs.len(),
                        embeddings.len()
                    )));
                }
                if dim != HIDDEN_SIZE || embeddings.iter().any(|v| v.len() != HIDDEN_SIZE) {
                    return Err(EmbedError::Provider {
                        status: 500,
                        message: format!("embedding dim {dim} != expected {HIDDEN_SIZE}"),
                    });
                }
                return Ok(EmbedResponse {
                    embeddings,
                    model,
                    dim,
                    usage: EmbedUsage {
                        prompt_tokens,
                        total_tokens,
                    },
                });
            }
            return Err(EmbedError::Parse(
                "unexpected broker response for embed".into(),
            ));
        }

        let mut guard = self.server.lock().await;
        let alive = guard.as_mut().is_some_and(ServerProcess::is_alive);
        if !alive {
            *guard = Some(self.start_server().await?);
        }
        let server = guard.as_ref().expect("llama-server started");

        let url = format!("{}/v1/embeddings", server.base_url);
        let body = serde_json::json!({
            "model": self.model_name,
            "input": request.inputs,
        });
        let resp = server
            .client
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| EmbedError::Transport(format!("llama-server request failed: {e}")))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| EmbedError::Transport(format!("read llama-server reply: {e}")))?;
        if !status.is_success() {
            return Err(EmbedError::Provider {
                status: status.as_u16(),
                message: String::from_utf8_lossy(&bytes).chars().take(400).collect(),
            });
        }

        let parsed: WireEmbedResponse =
            serde_json::from_slice(&bytes).map_err(|e| EmbedError::Parse(e.to_string()))?;
        let mut data = parsed.data;
        data.sort_by_key(|d| d.index);
        let embeddings: Vec<Vec<f32>> = data.into_iter().map(|d| d.embedding).collect();
        if embeddings.len() != request.inputs.len() {
            return Err(EmbedError::Parse(format!(
                "expected {} embeddings, got {}",
                request.inputs.len(),
                embeddings.len()
            )));
        }
        let dim = embeddings.first().map(Vec::len).unwrap_or(0);
        if dim != HIDDEN_SIZE || embeddings.iter().any(|v| v.len() != HIDDEN_SIZE) {
            return Err(EmbedError::Provider {
                status: 500,
                message: format!("embedding dim {dim} != expected {HIDDEN_SIZE}"),
            });
        }
        let prompt_tokens = parsed.usage.as_ref().map(|u| u.prompt_tokens).unwrap_or(0);
        let total_tokens = parsed
            .usage
            .as_ref()
            .map(|u| u.total_tokens)
            .unwrap_or(prompt_tokens);

        Ok(EmbedResponse {
            embeddings,
            model: self.model_name.clone(),
            dim,
            usage: EmbedUsage {
                prompt_tokens,
                total_tokens,
            },
        })
    }
}

/// Resolve the model directory or GGUF path for the local Qwen3 embedder.
pub fn resolve_model_dir(cfg: &crate::config::EmbedConfig) -> PathBuf {
    if let Some(custom) = cfg.model_dir.as_ref() {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    LlamaEmbedder::default_model_dir()
}

pub fn build_from_config(cfg: &crate::config::EmbedConfig) -> LlamaEmbedder {
    LlamaEmbedder::new(resolve_model_dir(cfg))
}

/// Sanity-check the `llama-cpp` runtime and local GGUF model without launching
/// `llama-server`.
pub fn precheck(cfg: &crate::config::EmbedConfig) -> Result<(), String> {
    let dir = resolve_model_dir(cfg);
    find_gguf_file(&dir)?;
    if !crate::model::engines::llama_cpp::is_server_installed() {
        return Err(
            "llama-cpp engine (llama-server) is not installed; run `yu engine update llama-cpp`"
                .into(),
        );
    }
    Ok(())
}

/// The one embedding instance of this computer. Every caller shares it, and the
/// broker keeps it loaded.
pub fn broker_spec(model_path: PathBuf) -> ModelSpec {
    ModelSpec {
        id: "embed:qwen3-embedding-0.6b".into(),
        task: crate::model::registry::Task::Embed,
        engine: crate::model::broker::llama_adapter::ENGINE_NAME.into(),
        model_path,
        mmproj_path: None,
        ctx_size: BROKER_CONTEXT_TOKENS,
        idle_timeout_secs: 0,
    }
}

/// The instance to load when the broker starts, if this computer has the model.
pub fn installed_spec() -> Option<ModelSpec> {
    let cfg = &crate::config::load_user_config().embed;
    precheck(cfg).ok()?;
    find_gguf_file(&resolve_model_dir(cfg)).ok().map(broker_spec)
}

/// Embedding call for pre-LLM semantic routing. Returns `None` when the broker
/// is not running or does not answer in time, so chat goes on without routing.
pub async fn embed_resident_fast(inputs: &[String]) -> Option<Vec<Vec<f32>>> {
    if inputs.is_empty() {
        return Some(Vec::new());
    }
    #[cfg(unix)]
    {
        if !crate::model::ipc::should_use_broker() {
            return None;
        }
        use crate::model::broker::adapter::{BrokerRequest, BrokerResponse, Priority};
        let spec = broker_spec(find_gguf_file(&LlamaEmbedder::default_model_dir()).ok()?);
        let timeout = if inputs.len() <= 1 {
            ROUTER_TIMEOUT
        } else {
            Duration::from_secs(15)
        };
        if let Some(BrokerResponse::Embed { embeddings, .. }) =
            crate::model::ipc::try_infer_if_running(
                spec,
                Priority::Interactive,
                BrokerRequest::Embed {
                    inputs: inputs.to_vec(),
                    model_name: Some(MODEL_NAME.into()),
                },
                timeout,
            )
            .await
        {
            return Some(embeddings);
        }
        None
    }
    #[cfg(not(unix))]
    {
        let _ = inputs;
        None
    }
}
