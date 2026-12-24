//! Existing user file indexer with real local model vectors and live updates.

use anyhow::{Context, Result};
use yuos_embed::{
    local::LocalEmbedder,
    walk::{FsEvent, Watcher},
    SemanticStore,
};
use yuos_semantic::{
    indexer::{self, IndexOutcome},
    Config,
};
use std::{
    collections::BTreeMap,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use tracing::{info, warn};

/// A change counts as saved once nothing has touched the file for this long.
/// Editors write, delete and rename several times for one save.
const SETTLE: Duration = Duration::from_secs(3);

/// A changed file with more new chunks than this takes minutes. It joins the
/// backlog, so the files being edited do not wait for it.
const MAX_LIVE_CHUNKS: usize = 64;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "yuos_semantic=info".into()),
        )
        .init();
    let config = Config::load_or_default()?;
    config.validate()?;
    let (chunk_chars, chunk_overlap) = indexer::chunk_parameters(&config);
    info!(
        configured_chunk_chars = config.chunk_chars,
        chunk_chars, chunk_overlap, "file chunks use the bounded local inference token budget"
    );
    let embedder = LocalEmbedder::default();
    // The model may still be downloading.
    while !embedder
        .status()
        .await
        .map_err(anyhow::Error::msg)
        .context("file index local embedding availability")?
        .configured
    {
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    let store = Arc::new(indexer::open_store(&indexer::database_path()?)?);
    let watcher = Watcher::spawn(config.topdirs.clone())?;
    let files = walk(&config, &config.topdirs)?;
    indexer::reconcile_files(&files, &store)?;
    let (backlog, queue) = mpsc::channel();
    for file in files {
        backlog.send(file)?;
    }
    std::thread::spawn({
        let (config, store) = (config.clone(), store.clone());
        move || index_backlog(&config, &store, &queue)
    });

    let mut changed = BTreeMap::new();
    loop {
        let wait = if changed.is_empty() { 15 } else { 1 };
        let mut event = watcher.recv_with_timeout(Duration::from_secs(wait));
        while let Some(received) = event {
            match received {
                FsEvent::Upsert(path) | FsEvent::Delete(path) => {
                    changed.insert(path, Instant::now());
                }
                FsEvent::Error(message) => {
                    anyhow::bail!("file watcher failed; indexer restart required: {message}")
                }
            }
            anyhow::ensure!(
                changed.len() <= 100_000,
                "file watcher batch exceeds its bound"
            );
            event = watcher.rx.try_recv().ok();
        }
        restart_if_reconfigured(&config, &watcher, &store)?;
        let settled: Vec<PathBuf> = changed
            .iter()
            .filter(|(_, at)| at.elapsed() >= SETTLE)
            .map(|(path, _)| path.clone())
            .collect();
        for path in settled {
            changed.remove(&path);
            for file in changed_files(&path, &config, &store)? {
                match indexer::index_file(&file, &config, &embedder, &store, MAX_LIVE_CHUNKS).await
                {
                    Ok(IndexOutcome::Deferred) => backlog.send(file)?,
                    Ok(_) => {}
                    Err(error) => {
                        warn!(path=%file.display(),error=%format!("{error:#}"),"updated file not indexed")
                    }
                }
            }
        }
    }
}

/// Indexes the files of the first sweep and large changed files, one by one.
/// This can take hours, so it pauses on battery.
#[tokio::main(flavor = "current_thread")]
async fn index_backlog(config: &Config, store: &SemanticStore, queue: &mpsc::Receiver<PathBuf>) {
    let embedder = LocalEmbedder::on_mains_only();
    while let Ok(path) = queue.recv() {
        match indexer::index_file(&path, config, &embedder, store, usize::MAX).await {
            Ok(IndexOutcome::Indexed) => info!(path=%path.display(), "file indexed"),
            Ok(_) => {}
            Err(error) => {
                warn!(path=%path.display(),error=%format!("{error:#}"),"file not indexed")
            }
        }
    }
}

/// The files to index after a change at `path`. Forgets a path that is gone.
fn changed_files(path: &Path, config: &Config, store: &SemanticStore) -> Result<Vec<PathBuf>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => walk(config, &[path.to_path_buf()]),
        Ok(metadata) if metadata.is_file() => Ok(vec![path.to_path_buf()]),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).context("inspect changed index source")
        }
        _ => {
            indexer::remove_file(path, store)?;
            Ok(Vec::new())
        }
    }
}

fn walk(config: &Config, directories: &[PathBuf]) -> Result<Vec<PathBuf>> {
    yuos_embed::walk::walk_filtered(directories, 100_000, &|path| config.is_skipped(path))
}

/// Starts the process over when its configuration changed or a source directory
/// appeared or went away. Files that did not change are not embedded again.
fn restart_if_reconfigured(
    config: &Config,
    watcher: &Watcher,
    store: &SemanticStore,
) -> Result<()> {
    let next = Config::load_or_default()?;
    next.validate()?;
    let available_roots: Vec<_> = next
        .topdirs
        .iter()
        .filter(|path| path.is_dir())
        .cloned()
        .collect();
    let rechunk = indexer::chunk_parameters(&next) != indexer::chunk_parameters(config);
    if next.topdirs == config.topdirs
        && next.skip_patterns == config.skip_patterns
        && next.max_file_mb == config.max_file_mb
        && available_roots == watcher.topdirs
        && !rechunk
    {
        return Ok(());
    }
    if rechunk {
        store.clear_all()?;
    }
    info!("index sources changed; starting over");
    Err(std::process::Command::new("/proc/self/exe").exec().into())
}
