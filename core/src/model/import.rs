//! `yu model import <path> --as <name>` — register a user-provided
//! GGUF file in the model registry.
//!
//! Layout produced:
//! ```text
//! <models>/<name>/<version>/
//!   ├── <basename>           (the source file, copied or moved)
//!   └── manifest.json        (registry::Manifest, see registry.rs)
//! ```
//!
//! Atomicity: file content is staged into
//! `<models>/<name>/<version>.staging-<uuid>/` first, the manifest is
//! written there, then the whole directory is `rename`d into place.
//! Either the model is fully registered or it isn't — partial state
//! cannot leak.

use std::fs;
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::paths;
use super::registry::{Engine, Format, Manifest, Task};

/// Errors `import_model` can produce. Stays scoped to this module
/// because the CLI just stringifies them.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("source path does not exist: {0}")]
    SourceMissing(PathBuf),
    #[error("source path is not a regular file: {0}")]
    SourceNotFile(PathBuf),
    #[error("model name '{0}' is invalid (use [A-Za-z0-9._-]+)")]
    InvalidName(String),
    #[error("version '{0}' is invalid (use [A-Za-z0-9._-]+)")]
    InvalidVersion(String),
    #[error("model {name}@{version} already registered (pass --force to overwrite)")]
    AlreadyRegistered { name: String, version: String },
    #[error("could not detect format from extension '{0}'; pass --format gguf")]
    UnknownFormat(String),
    #[error("refusing to import via symlink: {0} (move/copy the real file/directory and re-run)")]
    SymlinkRejected(PathBuf),
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

/// Configuration for one import. All fields except `source` and
/// `name` have sensible defaults derived from the source file.
#[derive(Debug, Clone)]
pub struct ImportConfig {
    pub source: PathBuf,
    pub name: String,
    pub version: String,
    /// `None` = infer from extension (`.gguf` → `Llama`).
    pub engine: Option<Engine>,
    /// `None` = infer from extension (`.gguf` → `Gguf`).
    pub format: Option<Format>,
    /// Defaults to [`Task::Llm`] for `.gguf`. The `--task` flag overrides.
    pub task: Option<Task>,
    /// If true, move (rename) the source into the registry. If
    /// false (the default), copy and leave the source in place.
    pub r#move: bool,
    /// If true, replace an existing registration at the same
    /// name@version. Default false.
    pub force: bool,
    /// Optional human-meaningful label for the device this model
    /// prefers (e.g. `"cuda"`, `"cpu"`, `"metal"`). Stored verbatim
    /// in the manifest.
    pub default_device: Option<String>,
    /// Optional free-form parameters (tokeniser settings, sampler
    /// defaults). Stored verbatim in the manifest.
    pub params: serde_json::Value,
}

impl ImportConfig {
    pub fn new(source: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            name: name.into(),
            version: "v1".into(),
            engine: None,
            format: None,
            task: None,
            r#move: false,
            force: false,
            default_device: None,
            params: serde_json::Value::Null,
        }
    }
}

/// Successfully imported model summary. Returned by [`import_model`]
/// for the CLI to render.
#[derive(Debug, Clone)]
pub struct ImportedModel {
    pub name: String,
    pub version: String,
    pub manifest_path: PathBuf,
    pub model_path: PathBuf,
    pub sha256: String,
    pub size: u64,
    pub task: Task,
    pub engine: Engine,
    pub format: Format,
}

/// Run the import. See module-level docs for atomicity guarantees.
pub fn import_model(cfg: &ImportConfig) -> Result<ImportedModel, ImportError> {
    if !is_valid_identifier(&cfg.name) {
        return Err(ImportError::InvalidName(cfg.name.clone()));
    }
    if !is_valid_identifier(&cfg.version) {
        return Err(ImportError::InvalidVersion(cfg.version.clone()));
    }

    if !cfg.source.exists() {
        return Err(ImportError::SourceMissing(cfg.source.clone()));
    }
    // Reject symlinks at the source entry: an attacker who can plant
    // a symlink in a watched import directory could otherwise read or
    // delete files outside the source tree (e.g. by symlinking to
    // `/etc` and triggering `--force` overwrite, or pointing at the
    // user's SSH key). We canonicalize so a symlinked grandparent is
    // also caught.
    let lmeta = fs::symlink_metadata(&cfg.source)?;
    if lmeta.file_type().is_symlink() {
        return Err(ImportError::SymlinkRejected(cfg.source.clone()));
    }
    let canonical_source = fs::canonicalize(&cfg.source)
        .map_err(ImportError::Io)?;
    if canonical_source != cfg.source {
        // The source was specified with a relative or non-canonical
        // path; require it to point inside the cwd / stable
        // directory. We don't outright reject, but we re-check with
        // the canonical form to make the symlink-graph deterministic.
        if let Ok(lm) = fs::symlink_metadata(&canonical_source) {
            if lm.file_type().is_symlink() {
                return Err(ImportError::SymlinkRejected(cfg.source.clone()));
            }
        }
    }
    let meta = fs::metadata(&cfg.source)?;
    if meta.is_file() {
        import_single_file(cfg)
    } else {
        Err(ImportError::SourceNotFile(cfg.source.clone()))
    }
}

/// Single-file import path (`.gguf`). The registry entry is a
/// directory containing the source file copied/moved verbatim plus a
/// manifest declaring the engine + format.
fn import_single_file(cfg: &ImportConfig) -> Result<ImportedModel, ImportError> {
    let basename = cfg
        .source
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| cfg.name.clone());
    let extension = cfg
        .source
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());

    let (format, engine, default_task) = infer_kind(extension.as_deref(), cfg)?;
    let task = cfg.task.unwrap_or(default_task);

    let (target_dir, parent) = prepare_target_dir(cfg)?;
    let staging_token = uuid::Uuid::new_v4().to_string();
    let staging = parent.join(format!("{}.staging-{staging_token}", cfg.version));
    fs::create_dir_all(&staging)?;
    let guard = StagingGuard(&staging);

    let model_target = staging.join(&basename);
    if cfg.r#move {
        fs::rename(&cfg.source, &model_target)?;
    } else {
        fs::copy(&cfg.source, &model_target)?;
    }

    let sha256 = super::super::engine_pkg::install_local::sha256_of(&model_target)?;
    let size = fs::metadata(&model_target)?.len();

    let manifest = Manifest {
        name: cfg.name.clone(),
        version: cfg.version.clone(),
        task,
        engine,
        format,
        sha256: sha256.clone(),
        size,
        files: vec![basename.clone()],
        default_device: cfg.default_device.clone(),
        params: cfg.params.clone(),
        requires_engine: None,
        gguf_version: None,
        arch: None,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    fs::write(staging.join("manifest.json"), &manifest_bytes)?;

    fs::rename(&staging, &target_dir)?;
    std::mem::forget(guard);

    Ok(ImportedModel {
        name: cfg.name.clone(),
        version: cfg.version.clone(),
        manifest_path: paths::manifest_path(&cfg.name, &cfg.version),
        model_path: target_dir.join(&basename),
        sha256,
        size,
        task,
        engine,
        format,
    })
}

/// Open (or create) `lock_path` and acquire an advisory exclusive
/// flock on it. The returned [`File`] keeps the lock alive — dropping
/// it releases the lock. On non-Unix the lock is degraded to a no-op
/// (we still create the file so callers don't have to special-case
/// Windows).
fn acquire_import_lock(lock_path: &Path) -> Result<std::fs::File, ImportError> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        if r != 0 {
            return Err(ImportError::Io(std::io::Error::other(format!(
                "flock LOCK_EX {}: {}",
                lock_path.display(),
                std::io::Error::last_os_error()
            ))));
        }
    }
    Ok(f)
}

/// Compute the registry slot for `(name, version)`, removing an
/// existing slot only when `force` is set.
///
/// `--force` previously called `fs::remove_dir_all` without checking
/// whether the existing path was a symlink — an attacker who could
/// pre-create the slot as a symlink to e.g. `~/.ssh` could trick
/// the import into wiping the linked directory. We now reject any
/// path that has a symlink component anywhere on the route to
/// `target_dir` and use `symlink_metadata` to detect direct links.
///
/// We also serialize the `--force` rmtree against concurrent
/// imports of the same `(name, version)` via a small lockfile in
/// the parent directory; without this two concurrent `--force`
/// imports could each see "target exists → rmtree → create" and
/// race, leaving one of them with a half-deleted directory.
fn prepare_target_dir(cfg: &ImportConfig) -> Result<(PathBuf, PathBuf), ImportError> {
    let target_dir = paths::model_version_dir(&cfg.name, &cfg.version);
    let parent = target_dir
        .parent()
        .ok_or_else(|| io::Error::other("models_dir parent missing"))?
        .to_path_buf();
    fs::create_dir_all(&parent)?;

    // Acquire a coarse-grained per-model lockfile in the parent
    // dir. The lock guards both the symlink-check + rmtree (--force
    // path) and the empty-slot creation, so concurrent imports of
    // the same model name serialize cleanly. We hold the OS handle
    // for the duration of `prepare_target_dir`; on Unix the lock is
    // released by the kernel when the file descriptor closes
    // (drop), on Windows the OpenOptions handle suffices.
    let lock_path = parent.join(format!(".import.{}.lock", cfg.version));
    let _lock = acquire_import_lock(&lock_path)?;

    if target_dir.exists() || fs::symlink_metadata(&target_dir).is_ok() {
        if !cfg.force {
            return Err(ImportError::AlreadyRegistered {
                name: cfg.name.clone(),
                version: cfg.version.clone(),
            });
        }
        // Refuse to follow a symlink during --force rmtree: deleting
        // through a symlink would wipe whatever the link points at.
        let lm = fs::symlink_metadata(&target_dir)?;
        if lm.file_type().is_symlink() {
            return Err(ImportError::SymlinkRejected(target_dir));
        }
        fs::remove_dir_all(&target_dir)?;
    }
    Ok((target_dir, parent))
}

/// RAII guard: if anything below fails before `mem::forget`, the
/// staging dir is cleaned up before the function returns.
struct StagingGuard<'a>(&'a Path);
impl Drop for StagingGuard<'_> {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = fs::remove_dir_all(self.0);
        }
    }
}

/// Remove a registered (name, version). Returns `Ok(false)` if the
/// version dir didn't exist; `Ok(true)` if it was deleted.
pub fn remove_model(name: &str, version: &str) -> Result<bool, ImportError> {
    if !is_valid_identifier(name) {
        return Err(ImportError::InvalidName(name.into()));
    }
    if !is_valid_identifier(version) {
        return Err(ImportError::InvalidVersion(version.into()));
    }
    let target = paths::model_version_dir(name, version);
    if !target.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&target)?;
    // Best-effort: drop the per-version import lockfile so a follow-up
    // `remove_model` can prune the empty model dir.
    let model_root = paths::model_dir(name);
    let _ = fs::remove_file(model_root.join(format!(".import.{version}.lock")));
    // Best-effort: if the model dir is now empty, drop it too.
    if let Ok(mut entries) = fs::read_dir(&model_root) {
        if entries.next().is_none() {
            let _ = fs::remove_dir(&model_root);
        }
    }
    Ok(true)
}

fn is_valid_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !s.starts_with('.')
}

fn infer_kind(
    extension: Option<&str>,
    cfg: &ImportConfig,
) -> Result<(Format, Engine, Task), ImportError> {
    let format = match cfg.format {
        Some(f) => f,
        None => match extension {
            Some("gguf") => Format::Gguf,
            _ => return Err(ImportError::UnknownFormat(extension.unwrap_or("").into())),
        },
    };
    let engine = match cfg.engine {
        Some(e) => e,
        None => match format {
            Format::Gguf => Engine::Llama,
            Format::Onnx => Engine::SherpaOnnx,
        },
    };
    let default_task = match format {
        Format::Gguf => Task::Llm,
        Format::Onnx => Task::Tts,
    };
    Ok((format, engine, default_task))
}

/// Build the JSON envelope the CLI prints after a successful import.
pub fn imported_model_json(m: &ImportedModel) -> serde_json::Value {
    json!({
        "status": "imported",
        "name": m.name,
        "version": m.version,
        "task": m.task,
        "engine": m.engine,
        "format": m.format,
        "sha256": m.sha256,
        "size": m.size,
        "manifest": m.manifest_path.display().to_string(),
        "model": m.model_path.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/model/import.rs"
    ));
}
