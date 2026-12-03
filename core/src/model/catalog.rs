//! Curated downloadable local GGUF model catalog.
//!
//! Single source of truth consumed by `yu model catalog`, `yu model download`,
//! and `yuosd` system settings (`ModelsStatus` / `ModelDownload` / `ModelRemove`).

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::paths;
use super::registry::{Engine, EngineRequirement, Format, Manifest, Task};
use crate::engine_pkg::{
    self,
    download::{DownloadError, DownloadOpts},
};

#[derive(Debug, Clone)]
pub struct DownloadFailure {
    pub kind: &'static str,
    pub detail: String,
}

impl std::fmt::Display for DownloadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

fn classify_download_error(err: &DownloadError) -> DownloadFailure {
    let kind = match err {
        DownloadError::Http(_) | DownloadError::TimedOut { .. } => "network",
        DownloadError::Status { .. } => "http",
        DownloadError::ChecksumMismatch { .. } => "checksum",
        DownloadError::Io(_) => "disk",
        _ => "unknown",
    };
    DownloadFailure {
        kind,
        detail: err.to_string(),
    }
}

fn classify_engine_error(detail: String) -> DownloadFailure {
    let lower = detail.to_ascii_lowercase();
    let kind = if lower.contains("checksum mismatch") || lower.contains("sha-256") {
        "checksum"
    } else if lower.contains("returned 4") || lower.contains("returned 5") {
        "http"
    } else if lower.contains("http:")
        || lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("github:")
    {
        "network"
    } else if lower.contains("io:") || lower.contains("permission") || lower.contains("no space") {
        "disk"
    } else {
        "unknown"
    };
    DownloadFailure { kind, detail }
}

/// Cleans up the staging directory automatically on error or task cancellation.
struct StagingGuard(Option<PathBuf>);

impl StagingGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CatalogModel {
    pub id: &'static str,
    pub name: &'static str,
    pub task: Task,
    pub task_label: &'static str,
    pub quant: &'static str,
    pub version: &'static str,
    pub filename: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
    pub arch: &'static str,
    pub min_llama_version: &'static str,
}

const CATALOG: &[CatalogModel] = &[CatalogModel {
    id: "qwen3-embedding-0.6b",
    name: "Qwen3-Embedding-0.6B",
    task: Task::Embed,
    task_label: "embed",
    quant: "Q8_0",
    version: "v1",
    filename: "Qwen3-Embedding-0.6B-Q8_0.gguf",
    url: "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/370f27d7550e0def9b39c1f16d3fbaa13aa67728/Qwen3-Embedding-0.6B-Q8_0.gguf",
    sha256: "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439",
    size_bytes: 639_150_592,
    arch: "qwen3",
    min_llama_version: engine_pkg::LLAMA_CPP_KNOWN_GOOD_VERSION,
}];

pub fn catalog() -> &'static [CatalogModel] {
    CATALOG
}

pub fn find(id: &str) -> Option<&'static CatalogModel> {
    CATALOG.iter().find(|entry| entry.id == id)
}

fn installed_dir(entry: &CatalogModel) -> Option<PathBuf> {
    let primary = paths::model_version_dir(entry.id, entry.version);
    if primary.join(entry.filename).is_file() {
        return Some(primary);
    }
    #[cfg(unix)]
    if std::env::var_os("YUOS_DATA_DIR").is_none() {
        let sys = PathBuf::from("/var/lib/yuos/models")
            .join(entry.id)
            .join(entry.version);
        if sys.join(entry.filename).is_file() {
            return Some(sys);
        }
    }
    None
}

pub fn is_installed(entry: &CatalogModel) -> bool {
    installed_dir(entry).is_some()
}

pub fn status_json() -> Value {
    let engine_info = engine_pkg::active_engine_info("llama-cpp");
    let engine_ready = super::engines::llama_cpp::is_server_installed();
    let models: Vec<Value> = CATALOG
        .iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "name": entry.name,
                "task": entry.task_label,
                "quant": entry.quant,
                "version": entry.version,
                "size_bytes": entry.size_bytes,
                "installed": is_installed(entry),
            })
        })
        .collect();
    json!({
        "engine": {
            "name": "llama-cpp",
            "installed": engine_ready,
            "version": engine_info.map(|(ver, _)| ver).unwrap_or_default(),
        },
        "models": models,
    })
}

/// Download the `llama-cpp` engine (if missing) and the cataloged GGUF model,
/// verifying SHA-256 and writing its registry manifest atomically.
pub async fn download<F>(id: &str, mut on_progress: F) -> Result<Value, DownloadFailure>
where
    F: FnMut(&str, u64, u64),
{
    let entry = find(id).ok_or_else(|| DownloadFailure {
        kind: "unknown",
        detail: format!("unknown catalog model: {id}"),
    })?;

    if !super::engines::llama_cpp::is_server_installed() {
        on_progress("engine", 0, 0);
        engine_pkg::ensure_installed_online("llama-cpp")
            .await
            .map_err(classify_engine_error)?;
    }

    let target_dir = paths::model_version_dir(entry.id, entry.version);
    if target_dir.join(entry.filename).is_file() && target_dir.join("manifest.json").is_file() {
        on_progress("model", entry.size_bytes, entry.size_bytes);
        return Ok(json!({
            "status": "already_installed",
            "id": entry.id,
            "path": target_dir.display().to_string(),
        }));
    }

    let parent = target_dir.parent().ok_or_else(|| DownloadFailure {
        kind: "disk",
        detail: "invalid model target path".to_string(),
    })?;
    fs::create_dir_all(parent).map_err(|e| DownloadFailure {
        kind: "disk",
        detail: format!("create models dir: {e}"),
    })?;

    let staging = parent.join(format!(
        ".{}.download-{}",
        entry.version,
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&staging).map_err(|e| DownloadFailure {
        kind: "disk",
        detail: format!("create staging dir: {e}"),
    })?;
    let mut guard = StagingGuard(Some(staging.clone()));

    let model_dest = staging.join(entry.filename);
    let expected_total = entry.size_bytes;
    let (bytes, sha256) = engine_pkg::download::stream_to_path(
        &model_dest,
        &DownloadOpts {
            url: entry.url,
            headers: &[],
            expected_sha256: Some(entry.sha256),
            label: entry.id,
        },
        |done, total| {
            let total = if total > 0 { total } else { expected_total };
            on_progress("model", done, total);
        },
    )
    .await
    .map_err(|err| classify_download_error(&err))?;

    let manifest = Manifest {
        name: entry.id.to_string(),
        version: entry.version.to_string(),
        task: entry.task,
        engine: Engine::Llama,
        format: Format::Gguf,
        sha256: sha256.clone(),
        size: bytes,
        files: vec![entry.filename.to_string()],
        default_device: None,
        params: Value::Object(serde_json::Map::new()),
        requires_engine: Some(EngineRequirement {
            name: "llama-cpp".to_string(),
            version: format!(">={}", entry.min_llama_version),
        }),
        gguf_version: Some(3),
        arch: Some(entry.arch.to_string()),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|err| DownloadFailure {
        kind: "unknown",
        detail: err.to_string(),
    })?;
    fs::write(staging.join("manifest.json"), manifest_bytes).map_err(|err| DownloadFailure {
        kind: "disk",
        detail: format!("write manifest: {err}"),
    })?;

    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::rename(&staging, &target_dir).map_err(|err| DownloadFailure {
        kind: "disk",
        detail: format!("activate downloaded model: {err}"),
    })?;
    guard.disarm();

    #[cfg(unix)]
    engine_pkg::make_shared_readable(&paths::models_dir());

    Ok(json!({
        "status": "downloaded",
        "id": entry.id,
        "version": entry.version,
        "bytes": bytes,
        "sha256": sha256,
        "path": target_dir.display().to_string(),
    }))
}

pub fn remove(id: &str) -> Result<bool, String> {
    let entry = find(id).ok_or_else(|| format!("unknown catalog model: {id}"))?;
    super::import::remove_model(entry.id, entry.version).map_err(|e| e.to_string())
}
