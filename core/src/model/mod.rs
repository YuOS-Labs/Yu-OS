//! `yu model` — kernel primitive for local model inference.
//!
//! Uses `llama.cpp` (GGUF) for local inference (embedding, LLM, multimodal).
//! Models are registered via `yu model import <path>` and downloaded models
//! are stored under the active user's `~/.local/share/yuos/models/`.

pub mod bench;
pub mod broker;
pub mod catalog;
pub mod compat;
pub mod engines;
pub mod host_memory;
pub mod import;
pub mod local_embedding;
pub mod ipc;
pub mod paths;
pub mod registry;
pub mod runtime;
pub mod service;
pub mod tasks;

use serde_json::{json, Value};

use tasks::decision::{self, DecisionRequest};
use tasks::embed::{self, EmbedRequest};
use tasks::imagegen::{self, ImageData, ImageGenRequest};
use tasks::stt::{self, SttMode, SttRequest};
use tasks::tts::{self, TtsRequest};

/// Dispatch a `yu model <command>` invocation.
pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    match command {
        "list" => Ok(json!({
            "models": registry::list().map_err(|e| e.to_string())?,
            "models_dir": paths::user_models_dir().display().to_string(),
        })),
        "catalog" => Ok(catalog::status_json()),
        "download" => run_download(args),
        "import" => run_import(args),
        "load" => run_load(args),
        "unload" => run_unload(args),
        "serve" => service::serve(),
        "infer" | "bench" => {
            Ok(json!({"status": "not_implemented", "phase": "0.5", "subcommand": command}))
        }
        "rm" => run_rm(args),
        "embed" => run_embed(args),
        "decide" => run_decide(args),
        "image" | "imagegen" => run_imagegen(args),
        "transcribe" | "stt" => run_transcribe(args, SttMode::Transcribe),
        "translate" => run_transcribe(args, SttMode::Translate),
        "stt-serve" => tasks::llama_stt::serve(),
        "speak" | "tts" => run_speak(args),
        "status" => run_status(),
        other => Err(format!(
            "unknown command: {other}. try: list | catalog | download | import | load | unload | serve | infer | embed | decide | image | transcribe | translate | speak | status | bench | rm"
        )),
    }
}

fn run_download(args: &[String]) -> Result<Value, String> {
    let id = args
        .iter()
        .find(|arg| arg.as_str() != "--progress-events")
        .ok_or_else(|| "usage: yu model download <model-id>".to_string())?;
    let emit_progress = args.iter().any(|arg| arg == "--progress-events");
    let work = async {
        catalog::download(id, |phase, done, total| {
            if emit_progress {
                eprintln!("YUOS_MODEL_PROGRESS\t{phase}\t{done}\t{total}");
            }
        })
        .await
        .map_err(|e| e.to_string())
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(work)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?
            .block_on(work),
    }
}

/// `yu model load <name>@<version>` — validates engine compat and loads the
/// model into the unified local Model Broker.
fn run_load(args: &[String]) -> Result<Value, String> {
    let spec_arg = args
        .first()
        .ok_or_else(|| "usage: yu model load <name>@<version>".to_string())?;
    let manifest = load_model_manifest(spec_arg)?;
    compat::check_engine_compat(&manifest).map_err(|e| e.to_string())?;

    let (name, version) = spec_arg
        .split_once('@')
        .ok_or_else(|| format!("expected <name>@<version>, got \"{spec_arg}\""))?;
    let dir = paths::model_version_dir(name, version);
    let primary = manifest
        .files
        .iter()
        .find(|f| !f.to_ascii_lowercase().contains("mmproj"))
        .map(|f| dir.join(f))
        .unwrap_or_else(|| dir.clone());
    let mmproj = manifest
        .files
        .iter()
        .find(|f| f.to_ascii_lowercase().contains("mmproj"))
        .map(|f| dir.join(f));
    let engine = match manifest.engine {
        registry::Engine::Llama => broker::llama_adapter::ENGINE_NAME,
        registry::Engine::SherpaOnnx => broker::onnx_adapter::ENGINE_NAME,
    };

    let model_spec = if name == tasks::llama_embed::MODEL_ID {
        tasks::llama_embed::broker_spec(primary)
    } else {
        broker::adapter::ModelSpec {
            id: spec_arg.to_string(),
            task: manifest.task,
            engine: engine.to_string(),
            model_path: primary,
            mmproj_path: mmproj,
            ctx_size: 0,
            idle_timeout_secs: 300,
        }
    };

    #[cfg(unix)]
    if ipc::should_use_broker() {
        let loaded = run_async(ipc::load(model_spec))?;
        return Ok(json!({
            "status": "loaded",
            "model": spec_arg,
            "requires_engine": manifest.requires_engine,
            "gguf_version": manifest.gguf_version,
            "arch": manifest.arch,
            "broker": loaded,
        }));
    }

    Ok(json!({
        "status": "compat_ok",
        "model": spec_arg,
        "requires_engine": manifest.requires_engine,
        "gguf_version": manifest.gguf_version,
        "arch": manifest.arch,
    }))
}

fn run_unload(args: &[String]) -> Result<Value, String> {
    let id = args
        .first()
        .ok_or_else(|| "usage: yu model unload <model-id>".to_string())?;
    #[cfg(unix)]
    let unloaded = run_async(ipc::unload(id))?;
    #[cfg(not(unix))]
    let unloaded = false;
    Ok(json!({
        "status": if unloaded { "unloaded" } else { "not_loaded" },
        "model": id,
    }))
}

fn run_status() -> Result<Value, String> {
    #[cfg(unix)]
    let broker_status = run_async(async { Ok(ipc::status_if_running().await) })?;
    #[cfg(not(unix))]
    let broker_status: Option<broker::BrokerStatus> = None;

    let models_loaded = broker_status
        .as_ref()
        .map(|s| s.loaded_models.len())
        .unwrap_or(0);
    #[cfg(unix)]
    let socket = ipc::broker_socket_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| paths::socket_path().display().to_string());
    #[cfg(not(unix))]
    let socket = paths::socket_path().display().to_string();

    Ok(json!({
        "status": "ok",
        "models_dir": paths::user_models_dir().display().to_string(),
        "cache_dir": paths::models_cache_dir().display().to_string(),
        "socket": socket,
        "engines_linked": engines::engines_linked(),
        "models_loaded": models_loaded,
        "broker": broker_status,
        "embed": embed_status_json(),
        "decision": decision::status(&crate::config::current_snapshot().decision),
        "imagegen": imagegen_status_json(),
        "stt": stt_status_json(),
        "tts": tts_status_json(),
    }))
}

fn run_async<F, T>(work: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>>,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(work)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?
            .block_on(work),
    }
}

/// Read and parse a model manifest at `<models_dir>/<name>/<version>/manifest.json`.
/// Used by `run_load` and reusable for any future caller (load,
/// pre-flight tools, MCP probes).
pub(crate) fn load_model_manifest(spec: &str) -> Result<registry::Manifest, String> {
    let (name, version) = spec
        .split_once('@')
        .ok_or_else(|| format!("expected <name>@<version>, got \"{spec}\""))?;
    let manifest_path = paths::models_dir()
        .join(name)
        .join(version)
        .join("manifest.json");
    if !manifest_path.is_file() {
        return Err(format!(
            "no manifest at {} (run `yu model import` first)",
            manifest_path.display()
        ));
    }
    let bytes = std::fs::read(&manifest_path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("manifest parse: {e}"))
}

/// `yu model import <path> --as <name> [--version v] [--task k]
/// [--engine llama] [--format gguf] [--move] [--force]
/// [--device cuda|cpu|vulkan|...]` — register a user-provided
/// GGUF file in the model registry.
fn run_import(args: &[String]) -> Result<Value, String> {
    use import::{imported_model_json, ImportConfig};

    if args.is_empty() {
        return Err(
            "usage: yu model import <path> --as <name> [--version <v>] \
             [--task llm|stt|tts|embed|decision|vision|imagegen] [--engine llama] \
             [--format gguf] [--move] [--force] [--device <name>]"
                .into(),
        );
    }

    let mut source = std::path::PathBuf::new();
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut task: Option<registry::Task> = None;
    let mut engine: Option<registry::Engine> = None;
    let mut format: Option<registry::Format> = None;
    let mut device: Option<String> = None;
    let mut move_flag = false;
    let mut force = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--as" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--as needs <name>".to_string())?;
                name = Some(v.clone());
                i += 2;
            }
            "--version" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--version needs <v>".to_string())?;
                version = Some(v.clone());
                i += 2;
            }
            "--task" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--task needs <kind>".to_string())?;
                task = Some(parse_task(v)?);
                i += 2;
            }
            "--engine" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--engine needs <name>".to_string())?;
                engine = Some(parse_engine(v)?);
                i += 2;
            }
            "--format" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--format needs <onnx|gguf>".to_string())?;
                format = Some(parse_format(v)?);
                i += 2;
            }
            "--device" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--device needs <name>".to_string())?;
                device = Some(v.clone());
                i += 2;
            }
            "--move" => {
                move_flag = true;
                i += 1;
            }
            "--force" => {
                force = true;
                i += 1;
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag for `model import`: {other}"));
            }
            other => {
                // First positional = source path.
                if source.as_os_str().is_empty() {
                    source = std::path::PathBuf::from(other);
                    i += 1;
                } else {
                    return Err(format!(
                        "unexpected positional argument: {other} (only one source path supported)"
                    ));
                }
            }
        }
    }

    if source.as_os_str().is_empty() {
        return Err("usage: yu model import <path> --as <name> ...".into());
    }
    let name = name.ok_or_else(|| "--as <name> is required".to_string())?;

    let mut cfg = ImportConfig::new(source, name);
    if let Some(v) = version {
        cfg.version = v;
    }
    cfg.task = task;
    cfg.engine = engine;
    cfg.format = format;
    cfg.r#move = move_flag;
    cfg.force = force;
    cfg.default_device = device;

    let imported = import::import_model(&cfg).map_err(|e| e.to_string())?;
    Ok(imported_model_json(&imported))
}

/// `yu model rm <name>@<version>` — remove a registered model
/// version. Idempotent: removing a missing entry returns
/// `{ "removed": false }` rather than erroring.
fn run_rm(args: &[String]) -> Result<Value, String> {
    let spec = args
        .first()
        .ok_or_else(|| "usage: yu model rm <name>@<version>".to_string())?;
    let (name, version) = spec
        .split_once('@')
        .ok_or_else(|| format!("expected <name>@<version>, got \"{spec}\""))?;
    let removed = import::remove_model(name, version).map_err(|e| e.to_string())?;
    Ok(json!({
        "removed": removed,
        "model": spec,
    }))
}

fn parse_task(v: &str) -> Result<registry::Task, String> {
    use registry::Task;
    match v.to_ascii_lowercase().as_str() {
        "llm" => Ok(Task::Llm),
        "stt" => Ok(Task::Stt),
        "tts" => Ok(Task::Tts),
        "embed" => Ok(Task::Embed),
        "decision" => Ok(Task::Decision),
        "vision" => Ok(Task::Vision),
        "imagegen" => Ok(Task::Imagegen),
        other => Err(format!(
            "unknown task: {other} (try llm|stt|tts|embed|decision|vision|imagegen)"
        )),
    }
}

fn parse_engine(v: &str) -> Result<registry::Engine, String> {
    use registry::Engine;
    match v.to_ascii_lowercase().as_str() {
        "llama" | "llama-cpp" | "llama_cpp" => Ok(Engine::Llama),
        other => Err(format!("unknown engine: {other} (try llama)")),
    }
}

fn parse_format(v: &str) -> Result<registry::Format, String> {
    use registry::Format;
    match v.to_ascii_lowercase().as_str() {
        "gguf" => Ok(Format::Gguf),
        other => Err(format!("unknown format: {other} (try gguf)")),
    }
}

fn embed_status_json() -> Value {
    let config = crate::config::current_snapshot();
    let cfg = &config.embed;
    let embedder = embed::build_from(cfg).ok().flatten();
    json!({
        "provider": cfg.provider,
        "model": embedder.as_ref().map_or(cfg.model.as_str(), |e| e.model()),
        "configured": embedder.as_ref().is_some_and(|e| e.is_configured()),
    })
}

fn run_decide(args: &[String]) -> Result<Value, String> {
    use std::io::Read;

    if !args.is_empty() {
        return Err("usage: yu model decide < request.json".into());
    }
    if crate::proc::current_session_info_for_caps().is_some_and(|session| session.app_id.is_some()) {
        return Err("the local decision task is not an App capability".into());
    }
    let cfg = crate::config::current_snapshot();
    let model = decision::DecisionModel::from_config(&cfg.decision)?
        .ok_or("configure decision.model before using the decision task")?;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take((decision::MAX_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > decision::MAX_REQUEST_BYTES {
        return Err("decision request is too large".into());
    }
    let request: DecisionRequest =
        serde_json::from_slice(&bytes).map_err(|_| "stdin must be a decision request")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let result = runtime.block_on(model.decide(&request))?;
    serde_json::to_value(result).map_err(|error| error.to_string())
}

fn imagegen_status_json() -> Value {
    let config = crate::config::current_snapshot();
    let cfg = &config.imagegen;
    let configured = match imagegen::build_from(cfg) {
        Ok(Some(g)) => g.is_configured(),
        _ => false,
    };
    json!({
        "provider": cfg.provider,
        "model": cfg.model,
        "configured": configured,
    })
}

fn stt_status_json() -> Value {
    let config = crate::config::current_snapshot();
    let cfg = &config.stt;
    let configured = match stt::build_from(cfg) {
        Ok(Some(s)) => s.is_configured(),
        _ => false,
    };
    json!({
        "provider": cfg.provider,
        "model": cfg.model,
        "configured": configured,
    })
}

fn tts_status_json() -> Value {
    let config = crate::config::current_snapshot();
    let cfg = &config.tts;
    let configured = match tts::build_from(cfg) {
        Ok(Some(t)) => t.is_configured(),
        _ => false,
    };
    json!({
        "provider": cfg.provider,
        "model": cfg.model,
        "configured": configured,
    })
}

/// `yu model embed <text>`
///
/// For multiple inputs, pass `--input <text>` repeatedly or `--inputs-file <path>`
/// (one input per line).
///
/// The model is fixed to [`embed::MODEL_NAME`] — see that const's
/// doc comment for why there is no `--model` override.
fn run_embed(args: &[String]) -> Result<Value, String> {
    let mut inputs: Vec<String> = Vec::new();
    let mut local_only = false;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--local" => {
                if local_only { return Err("--local may not be repeated".into()); }
                local_only = true;
                i += 1;
            }
            "--input" => {
                let v = args
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| "--input requires a value".to_string())?;
                inputs.push(v);
                i += 2;
            }
            "--inputs-file" => {
                let path = args
                    .get(i + 1)
                    .ok_or_else(|| "--inputs-file requires a path".to_string())?;
                let body =
                    std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
                for line in body.lines() {
                    let s = line.trim();
                    if !s.is_empty() {
                        inputs.push(s.to_string());
                    }
                }
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag: {other}"));
            }
            _ => {
                positional.push(args[i].clone());
                i += 1;
            }
        }
    }
    if inputs.is_empty() {
        if positional.is_empty() {
            return Err("usage: yu model embed <text> [--input <text> ...]".into());
        }
        // Treat all positional args joined by space as a single input.
        inputs.push(positional.join(" "));
    }

    let mut cfg = crate::config::current_snapshot().embed.clone();
    if local_only { cfg.provider = "local".into(); }
    let embedder = embed::build_from(&cfg)
        .map_err(|e| format!("embed config: {e}"))?
        .ok_or_else(|| {
            "embedding provider is disabled or unavailable (run `yu agent setup embed` \
             to configure embeddings)"
                .to_string()
        })?;
    if !embedder.is_configured() {
        if matches!(cfg.provider.as_str(), "" | "auto" | "local" | "qwen3-local") {
            if let Err(err) = tasks::llama_embed::precheck(&cfg) {
                return Err(format!("local embed provider not configured: {err}"));
            }
        }
        return Err(format!(
            "embed provider \"{}\" missing API key (set api_key_credential or api_key_env)",
            cfg.provider
        ));
    }
    // Block on the runtime — the CLI is sync.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let resp = rt
        .block_on(embedder.embed(EmbedRequest {
            inputs: inputs.clone(),
        }))
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "model": resp.model,
        "dim": resp.dim,
        "count": resp.embeddings.len(),
        "embeddings": resp.embeddings,
        "usage": {
            "prompt_tokens": resp.usage.prompt_tokens,
            "total_tokens": resp.usage.total_tokens,
        },
    }))
}

/// `yu model image <prompt> [--out PATH] [--size 1024x1024] [--quality medium] [--n 1] [--format png]`
///
/// Saves the first generated image to `--out` (default `yuos-image.<ext>`)
/// and prints metadata. If the provider returns a URL instead of base64,
/// the URL is returned in the JSON without download.
fn run_imagegen(args: &[String]) -> Result<Value, String> {
    let mut prompt_parts: Vec<String> = Vec::new();
    let mut size: Option<String> = None;
    let mut quality: Option<String> = None;
    let mut format: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut n: u32 = 1;
    let mut model_override: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--size" => {
                size = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--size requires a value".to_string())?,
                );
                i += 2;
            }
            "--quality" => {
                quality = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--quality requires a value".to_string())?,
                );
                i += 2;
            }
            "--format" => {
                format = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--format requires a value".to_string())?,
                );
                i += 2;
            }
            "--out" => {
                out_path = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--out requires a path".to_string())?,
                );
                i += 2;
            }
            "--n" => {
                n = args
                    .get(i + 1)
                    .ok_or_else(|| "--n requires a value".to_string())?
                    .parse()
                    .map_err(|e: std::num::ParseIntError| e.to_string())?;
                i += 2;
            }
            "--model" => {
                model_override = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--model requires a value".to_string())?,
                );
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag: {other}"));
            }
            _ => {
                prompt_parts.push(args[i].clone());
                i += 1;
            }
        }
    }
    if prompt_parts.is_empty() {
        return Err(
            "usage: yu model image <prompt> [--size WxH] [--quality medium] [--n 1] [--format png] [--out FILE]"
                .into(),
        );
    }
    let prompt = prompt_parts.join(" ");

    let mut cfg = crate::config::current_snapshot().imagegen.clone();
    if let Some(m) = model_override {
        cfg.model = m;
    }
    let generator = imagegen::build_from(&cfg)
        .map_err(|e| format!("imagegen config: {e}"))?
        .ok_or_else(|| {
            "image generation is disabled (provider=\"none\"). Set [imagegen] in config.json"
                .to_string()
        })?;
    if !generator.is_configured() {
        return Err(format!(
            "imagegen provider \"{}\" missing API key (set api_key_credential or api_key_env)",
            cfg.provider
        ));
    }

    let request_format = format.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let resp = rt
        .block_on(generator.generate(ImageGenRequest {
            prompt: prompt.clone(),
            size,
            quality,
            n,
            format: request_format,
        }))
        .map_err(|e| e.to_string())?;

    // Choose the on-disk extension.
    let ext = format
        .or_else(|| Some(cfg.default_format.clone()))
        .unwrap_or_else(|| "png".into());
    let mut saved_paths: Vec<String> = Vec::new();
    let mut url_results: Vec<String> = Vec::new();
    for (idx, image) in resp.images.iter().enumerate() {
        match image {
            ImageData::Base64 { data } => {
                let bytes = base64_decode(data).map_err(|e| format!("base64: {e}"))?;
                let path = match (&out_path, idx) {
                    (Some(p), 0) if resp.images.len() == 1 => p.clone(),
                    (Some(p), n) => insert_index_in_path(p, n, &ext),
                    (None, n) => format!("yuos-image-{n}.{ext}"),
                };
                std::fs::write(&path, &bytes).map_err(|e| format!("write {path}: {e}"))?;
                saved_paths.push(path);
            }
            ImageData::Url { url } => {
                url_results.push(url.clone());
            }
        }
    }
    Ok(json!({
        "model": resp.model,
        "count": resp.images.len(),
        "saved": saved_paths,
        "urls": url_results,
    }))
}

fn insert_index_in_path(p: &str, idx: usize, ext: &str) -> String {
    let path = std::path::Path::new(p);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("yuos-image");
    let parent = path.parent();
    let new_name = format!("{stem}-{idx}.{ext}");
    match parent {
        Some(parent) if !parent.as_os_str().is_empty() => {
            parent.join(new_name).display().to_string()
        }
        _ => new_name,
    }
}

fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|e| e.to_string())
}

/// `yu model transcribe <audio-path> [--language en] [--prompt "..."]
/// [--format json|text|verbose_json|srt|vtt] [--temperature 0.0]
/// [--model NAME] [--out FILE]`
///
/// `yu model translate <audio-path> [...]` is the same but uses the
/// `/audio/translations` endpoint (always returns English).
fn run_transcribe(args: &[String], mode: SttMode) -> Result<Value, String> {
    let mut audio_path: Option<String> = None;
    let mut language: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut response_format: Option<String> = None;
    let mut temperature: Option<f32> = None;
    let mut model_override: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--language" | "--lang" => {
                language = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--language requires a value".to_string())?,
                );
                i += 2;
            }
            "--prompt" => {
                prompt = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--prompt requires a value".to_string())?,
                );
                i += 2;
            }
            "--format" | "--response-format" => {
                response_format = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--format requires a value".to_string())?,
                );
                i += 2;
            }
            "--temperature" => {
                temperature = Some(
                    args.get(i + 1)
                        .ok_or_else(|| "--temperature requires a value".to_string())?
                        .parse()
                        .map_err(|e: std::num::ParseFloatError| e.to_string())?,
                );
                i += 2;
            }
            "--model" => {
                model_override = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--model requires a value".to_string())?,
                );
                i += 2;
            }
            "--out" => {
                out_path = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--out requires a path".to_string())?,
                );
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag: {other}"));
            }
            _ => {
                if audio_path.is_none() {
                    audio_path = Some(args[i].clone());
                } else {
                    return Err(format!("unexpected positional arg: {}", args[i]));
                }
                i += 1;
            }
        }
    }

    let audio_path = audio_path.ok_or_else(|| {
        "usage: yu model transcribe <audio-path> [--language LL] [--prompt ...] [--format json|text|verbose_json|srt|vtt]"
            .to_string()
    })?;
    let audio = std::fs::read(&audio_path).map_err(|e| format!("read {audio_path}: {e}"))?;
    let filename = std::path::Path::new(&audio_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("audio")
        .to_string();

    let mut cfg = crate::config::current_snapshot().stt.clone();
    if let Some(m) = model_override {
        cfg.model = m;
    }
    let stt_impl = stt::build_from(&cfg)
        .map_err(|e| format!("stt config: {e}"))?
        .ok_or_else(|| {
            "STT is disabled (provider=\"none\"). Set [stt] in config.json".to_string()
        })?;
    if !stt_impl.is_configured() {
        if matches!(cfg.provider.as_str(), "local" | "qwen3-local") {
            if let Err(err) = tasks::llama_stt::precheck(&cfg) {
                return Err(format!("local stt provider not configured: {err}"));
            }
        }
        return Err(format!(
            "stt provider \"{}\" missing API key (set api_key_credential or api_key_env)",
            cfg.provider
        ));
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let resp = rt
        .block_on(stt_impl.transcribe(SttRequest {
            audio,
            filename,
            language,
            prompt,
            response_format,
            temperature,
            mode,
        }))
        .map_err(|e| e.to_string())?;

    if let Some(path) = out_path {
        std::fs::write(&path, &resp.text).map_err(|e| format!("write {path}: {e}"))?;
    }
    Ok(json!({
        "text": resp.text,
        "model": resp.model,
        "language": resp.language,
        "mode": match mode { SttMode::Transcribe => "transcribe", SttMode::Translate => "translate" },
    }))
}

/// `yu model speak <text> --out FILE [--voice alloy] [--format mp3]
/// [--speed 1.0] [--instructions "..."] [--model NAME]`
fn run_speak(args: &[String]) -> Result<Value, String> {
    use std::io::Read;
    let mut text_parts: Vec<String> = Vec::new();
    let mut stdin = false;
    let mut play = false;
    let mut voice: Option<String> = None;
    let mut format: Option<String> = None;
    let mut speed: Option<f32> = None;
    let mut instructions: Option<String> = None;
    let mut model_override: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stdin" => {
                stdin = true;
                i += 1;
            }
            "--play" => {
                play = true;
                i += 1;
            }
            "--voice" => {
                voice = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--voice requires a value".to_string())?,
                );
                i += 2;
            }
            "--format" => {
                format = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--format requires a value".to_string())?,
                );
                i += 2;
            }
            "--speed" => {
                speed = Some(
                    args.get(i + 1)
                        .ok_or_else(|| "--speed requires a value".to_string())?
                        .parse()
                        .map_err(|e: std::num::ParseFloatError| e.to_string())?,
                );
                i += 2;
            }
            "--instructions" => {
                instructions = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--instructions requires a value".to_string())?,
                );
                i += 2;
            }
            "--model" => {
                model_override = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--model requires a value".to_string())?,
                );
                i += 2;
            }
            "--out" => {
                out_path = Some(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| "--out requires a path".to_string())?,
                );
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag: {other}"));
            }
            _ => {
                text_parts.push(args[i].clone());
                i += 1;
            }
        }
    }
    if play && out_path.is_some() {
        return Err("--play and --out are mutually exclusive".into());
    }
    let text = match (stdin, text_parts.is_empty()) {
        (true, true) => {
            const MAX_STDIN_BYTES: u64 = 32 * 1024;
            let mut text = String::new();
            std::io::stdin()
                .take(MAX_STDIN_BYTES + 1)
                .read_to_string(&mut text)
                .map_err(|e| format!("read speech text: {e}"))?;
            if text.len() as u64 > MAX_STDIN_BYTES {
                return Err("speech text exceeds 32 KiB".into());
            }
            text
        }
        (false, false) => text_parts.join(" "),
        _ => return Err("usage: yu model speak (<text> | --stdin) [--out FILE | --play] [--format wav] [--speed 1.0]".into()),
    };

    let mut cfg = crate::config::current_snapshot().tts.clone();
    if play && cfg.provider == "none" {
        return Ok(json!({"status": "disabled"}));
    }
    if let Some(m) = model_override {
        cfg.model = m;
    }
    let tts_impl = tts::build_from(&cfg)
        .map_err(|e| format!("tts config: {e}"))?
        .ok_or_else(|| {
            "TTS is disabled (provider=\"none\"). Set [tts] in config.json".to_string()
        })?;
    if !tts_impl.is_configured() {
        return Err(format!(
            "tts provider \"{}\" missing API key (set api_key_credential or api_key_env)",
            cfg.provider
        ));
    }

    if play && format.is_none() {
        format = Some("wav".into());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let resp = rt
        .block_on(tts_impl.synthesize(TtsRequest {
            text,
            voice,
            format,
            speed,
            instructions,
        }))
        .map_err(|e| e.to_string())?;

    if play {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = dir.path().join(format!("speech.{}", resp.format));
        std::fs::write(&path, &resp.audio).map_err(|e| format!("write speech audio: {e}"))?;
        let status = std::process::Command::new("/usr/bin/pw-play")
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("start speech playback: {e}"))?;
        if !status.success() {
            return Err(format!("speech playback exited with {status}"));
        }
        return Ok(json!({"status": "played", "model": resp.model}));
    }
    let path = out_path.unwrap_or_else(|| format!("yuos-speech.{}", resp.format));
    std::fs::write(&path, &resp.audio).map_err(|e| format!("write {path}: {e}"))?;
    Ok(json!({
        "saved": path,
        "bytes": resp.audio.len(),
        "format": resp.format,
        "model": resp.model,
    }))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/model.rs"
    ));
}
