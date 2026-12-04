//! Curated downloadable local GGUF model catalog.
//!
//! Single source of truth consumed by `yu model catalog`, `yu model download`,
//! and `yuosd` system settings (`ModelsStatus` / `ModelDownload` / `ModelRemove`).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use futures_util::future::try_join_all;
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
pub struct CatalogFile {
    pub filename: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct CatalogModel {
    pub id: &'static str,
    pub name: &'static str,
    pub task: Task,
    pub task_label: &'static str,
    pub quant: &'static str,
    pub version: &'static str,
    pub files: &'static [CatalogFile],
    pub arch: &'static str,
    pub min_llama_version: &'static str,
}

impl CatalogModel {
    pub fn total_size_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size_bytes).sum()
    }
}

const CATALOG: &[CatalogModel] = &[
    CatalogModel {
        id: "qwen3-embedding-0.6b",
        name: "Qwen3-Embedding-0.6B",
        task: Task::Embed,
        task_label: "embed",
        quant: "Q8_0",
        version: "v1",
        files: &[CatalogFile {
            filename: "Qwen3-Embedding-0.6B-Q8_0.gguf",
            url: "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/370f27d7550e0def9b39c1f16d3fbaa13aa67728/Qwen3-Embedding-0.6B-Q8_0.gguf",
            sha256: "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439",
            size_bytes: 639_150_592,
        }],
        arch: "qwen3",
        min_llama_version: engine_pkg::LLAMA_CPP_KNOWN_GOOD_VERSION,
    },
    CatalogModel {
        id: "qwen3-asr-1.7b",
        name: "Qwen3-ASR-1.7B",
        task: Task::Stt,
        task_label: "stt",
        quant: "Q4_K_M",
        version: "v1",
        files: &[
            CatalogFile {
                filename: "Qwen3-ASR-1.7B.Q4_K_M.gguf",
                url: "https://huggingface.co/mradermacher/Qwen3-ASR-1.7B-GGUF/resolve/664b960e358348943aefcdc26b3cf09eff1fb0ac/Qwen3-ASR-1.7B.Q4_K_M.gguf",
                sha256: "3893b8926065bbff3da7586d21d8711a9b4fa4fa8f12cd0cefad58e31b2660b6",
                size_bytes: 1_282_435_552,
            },
            CatalogFile {
                filename: "Qwen3-ASR-1.7B.mmproj-Q8_0.gguf",
                url: "https://huggingface.co/mradermacher/Qwen3-ASR-1.7B-GGUF/resolve/664b960e358348943aefcdc26b3cf09eff1fb0ac/Qwen3-ASR-1.7B.mmproj-Q8_0.gguf",
                sha256: "780b5b48dfbc23c219cc9d3da9fdaccc7da567fa661b3724d19bda50fbcfc8c3",
                size_bytes: 355_709_472,
            },
        ],
        arch: "qwen3",
        min_llama_version: engine_pkg::LLAMA_CPP_KNOWN_GOOD_VERSION,
    },
];

pub fn catalog() -> &'static [CatalogModel] {
    CATALOG
}

pub fn find(id: &str) -> Option<&'static CatalogModel> {
    CATALOG.iter().find(|entry| entry.id == id)
}

fn dir_has_all_files(dir: &std::path::Path, entry: &CatalogModel) -> bool {
    entry.files.iter().all(|f| dir.join(f.filename).is_file())
}

fn installed_dir(entry: &CatalogModel) -> Option<PathBuf> {
    let primary = paths::model_version_dir(entry.id, entry.version);
    if dir_has_all_files(&primary, entry) {
        return Some(primary);
    }
    #[cfg(unix)]
    if crate::paths::uses_shared_user_stores() {
        let sys = PathBuf::from("/var/lib/yuos/models")
            .join(entry.id)
            .join(entry.version);
        if dir_has_all_files(&sys, entry) {
            return Some(sys);
        }
    }
    None
}

fn user_installed_dir(home: &std::path::Path, entry: &CatalogModel) -> Option<PathBuf> {
    let dir = paths::owner_model_version_dir(home, entry.id, entry.version);
    dir_has_all_files(&dir, entry).then_some(dir)
}

pub fn is_installed_for_owner(entry: &CatalogModel, home: &std::path::Path) -> bool {
    is_installed(entry) || user_installed_dir(home, entry).is_some()
}

pub fn is_installed(entry: &CatalogModel) -> bool {
    installed_dir(entry).is_some()
}

pub fn status_json() -> Value {
    status_json_for_owner_home(None)
}

pub fn status_json_for_owner_home(home: Option<&std::path::Path>) -> Value {
    let owner_engine =
        home.and_then(|home| engine_pkg::active_engine_info_for_owner_home("llama-cpp", home));
    let engine_info = owner_engine
        .clone()
        .or_else(|| engine_pkg::active_engine_info("llama-cpp"));
    let engine_ready = engine_info.as_ref().is_some_and(|(_, root)| {
        let binary = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        root.join("bin").join(binary).is_file() || root.join(binary).is_file()
    });
    let models: Vec<Value> = CATALOG
        .iter()
        .map(|entry| {
            let managed = is_installed(entry);
            let installed = home
                .map(|home| is_installed_for_owner(entry, home))
                .unwrap_or_else(|| {
                    managed
                        || crate::paths::uses_shared_user_stores()
                            && dir_has_all_files(
                                &paths::user_model_version_dir(entry.id, entry.version),
                                entry,
                            )
                });
            json!({
                "id": entry.id,
                "name": entry.name,
                "task": entry.task_label,
                "quant": entry.quant,
                "version": entry.version,
                "size_bytes": entry.total_size_bytes(),
                "installed": installed,
                "managed": managed,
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

/// Download the `llama-cpp` engine (if missing) and the cataloged GGUF model files,
/// verifying SHA-256 and writing its registry manifest atomically.
pub async fn download<F>(id: &str, mut on_progress: F) -> Result<Value, DownloadFailure>
where
    F: FnMut(&str, u64, u64) + Send,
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

    let total_expected = entry.total_size_bytes();
    let target_dir = paths::user_model_version_dir(entry.id, entry.version);
    if dir_has_all_files(&target_dir, entry) && target_dir.join("manifest.json").is_file() {
        on_progress("model", total_expected, total_expected);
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

    let per_file_done: Vec<AtomicU64> = entry.files.iter().map(|_| AtomicU64::new(0)).collect();
    let per_file_total: Vec<AtomicU64> = entry
        .files
        .iter()
        .map(|f| AtomicU64::new(f.size_bytes))
        .collect();
    let progress_cb = Mutex::new(on_progress);

    let downloads = entry.files.iter().enumerate().map(|(idx, file)| {
        let dest = staging.join(file.filename);
        let per_done = &per_file_done;
        let per_total = &per_file_total;
        let cb = &progress_cb;
        async move {
            engine_pkg::download::stream_to_path(
                &dest,
                &DownloadOpts {
                    url: file.url,
                    headers: &[],
                    expected_sha256: Some(file.sha256),
                    label: file.filename,
                },
                |done, total| {
                    per_done[idx].store(done, Ordering::Relaxed);
                    if total > 0 {
                        per_total[idx].store(total, Ordering::Relaxed);
                    }
                    let sum_done: u64 = per_done.iter().map(|a| a.load(Ordering::Relaxed)).sum();
                    let sum_total: u64 = per_total.iter().map(|a| a.load(Ordering::Relaxed)).sum();
                    if let Ok(mut f) = cb.lock() {
                        f("model", sum_done, sum_total);
                    }
                },
            )
            .await
            .map_err(|err| classify_download_error(&err))
        }
    });

    let results = try_join_all(downloads).await?;
    let bytes: u64 = results.iter().map(|(b, _)| *b).sum();
    let sha256 = results
        .first()
        .map(|(_, s)| s.clone())
        .unwrap_or_default();

    let manifest = Manifest {
        name: entry.id.to_string(),
        version: entry.version.to_string(),
        task: entry.task,
        engine: Engine::Llama,
        format: Format::Gguf,
        sha256: sha256.clone(),
        size: bytes,
        files: entry.files.iter().map(|f| f.filename.to_string()).collect(),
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
    engine_pkg::make_shared_readable(&paths::user_models_dir());

    Ok(json!({
        "status": "downloaded",
        "id": entry.id,
        "version": entry.version,
        "bytes": bytes,
        "sha256": sha256,
        "path": target_dir.display().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/model/catalog.rs"
    ));
}

pub fn remove(id: &str) -> Result<bool, String> {
    let entry = find(id).ok_or_else(|| format!("unknown catalog model: {id}"))?;
    super::import::remove_model(entry.id, entry.version).map_err(|e| e.to_string())
}
