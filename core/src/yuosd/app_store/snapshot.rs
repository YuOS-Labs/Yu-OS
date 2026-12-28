//! Direct signed snapshot delivery for Yu Apps — completely independent of APT.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::apps::installation::DirectoryInstall;
use crate::apps::store::{self, Catalog, Record};
use crate::i18n::tr;
use crate::yuosd::state::DaemonState;

use super::overlay;
use super::{apps_root, read_json, retire_installed, root, secure_directory, with_mutation, write_json};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub app_id: String,
    pub package: String,
    pub release_version: String,
    pub app_version: String,
    pub content_digest: String,
    #[serde(default)]
    pub synced_files: Vec<PathBuf>,
}

fn installed_dir() -> PathBuf {
    root().join("installed")
}

fn receipt_path(app_id: &str) -> PathBuf {
    installed_dir().join(format!("{app_id}.json"))
}

fn staging_dir(request_id: &str) -> Result<PathBuf, String> {
    if request_id.len() != 32 || !request_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid snapshot request identifier".into());
    }
    Ok(root().join("staging").join(request_id))
}

pub(crate) fn installed_receipts() -> BTreeMap<String, Receipt> {
    let Ok(entries) = std::fs::read_dir(installed_dir()) else {
        return BTreeMap::new();
    };
    let mut receipts = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if let Ok(receipt) = read_json::<Receipt>(&path) {
            receipts.insert(receipt.app_id.clone(), receipt);
        }
    }
    receipts
}

/// Bytes of snapshot archives downloaded so far for a running transaction.
pub(crate) fn download_progress(request_id: &str) -> Option<Value> {
    let dir = staging_dir(request_id).ok()?;
    let total: u64 = std::fs::read_to_string(dir.join("download-total"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let done: u64 = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("gz"))
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum();
    Some(json!({"total": total, "done": done.min(total)}))
}

fn select_records<'a>(
    catalog: &'a Catalog,
    package: &str,
    version: &str,
) -> Result<Vec<&'a Record>, String> {
    let arch = store::architecture();
    let entry = catalog
        .packages
        .iter()
        .find(|pkg| {
            pkg.package == package
                && pkg.version == version
                && (pkg.architecture == arch || pkg.architecture == "all")
        })
        .ok_or_else(|| {
            tr(
                format!("Release {package} {version} is not in the signed Store catalog; refresh and retry"),
                format!("已签名的应用商店目录中没有 {package} {version}；请刷新后重试"),
            )
        })?;
    let mut records = Vec::new();
    for app_id in &entry.apps {
        let record = catalog
            .apps
            .iter()
            .find(|rec| {
                rec.app_id == *app_id
                    && rec.delivery.package_sha256 == entry.sha256
                    && rec.desktop_available()
            })
            .ok_or_else(|| tr(
                format!("Catalog missing signed snapshot for {app_id}"),
                format!("目录中缺少 {app_id} 的已签名快照"),
            ))?;
        records.push(record);
    }
    if records.is_empty() {
        return Err(tr(
            format!("Release {package} {version} has no signed App snapshots"),
            format!("{package} {version} 没有已签名的 App 快照"),
        ));
    }
    if records.iter().any(|record| record.is_system()) {
        return Err(tr(
            format!("{package} is a system app and updates through system APT"),
            format!("{package} 是系统 App，通过系统 APT 更新"),
        ));
    }
    Ok(records)
}

async fn download_verified_archive(
    client: &reqwest::Client,
    record: &Record,
    destination: &Path,
) -> Result<(), String> {
    let url = record.artifact_url();
    let parsed = url::Url::parse(&url).map_err(|error| error.to_string())?;
    let response = client
        .get(parsed)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|error| tr(
            format!("App snapshot download failed: {error}"),
            format!("下载 App 快照失败：{error}"),
        ))?
        .error_for_status()
        .map_err(|error| tr(
            format!("Official App snapshot is unavailable: {error}"),
            format!("官方 App 快照不可用：{error}"),
        ))?;
    if response
        .content_length()
        .is_some_and(|length| length > record.artifact.size || length > store::MAX_DOWNLOAD)
    {
        return Err(tr("App snapshot exceeds its declared size", "App 快照超出其声明的大小").into());
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut written = 0_u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| error.to_string())?;
        written = written
            .checked_add(chunk.len() as u64)
            .ok_or("App snapshot size overflow")?;
        if written > record.artifact.size || written > store::MAX_DOWNLOAD {
            return Err(tr(
                "App snapshot download exceeds its authenticated size",
                "下载的 App 快照超出经过验证的大小",
            ).into());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(|error| error.to_string())?;
    }
    file.flush().map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    if written != record.artifact.size {
        return Err(tr("App snapshot download was truncated", "下载的 App 快照不完整").into());
    }
    if hex::encode(hasher.finalize()) != record.artifact.sha256 {
        return Err(tr(
            "Downloaded App snapshot failed SHA256 verification",
            "下载的 App 快照未通过 SHA256 验证",
        ).into());
    }
    Ok(())
}

/// Install or update every App in `package=version` directly from signed snapshots.
pub(crate) async fn install_release(
    state: &DaemonState,
    request_id: &str,
    package: &str,
    version: &str,
    dispatch: impl FnMut() -> Result<(), String>,
) -> Result<Value, String> {
    super::initialize()?;
    let catalog = super::package_catalog().await?;
    let records: Vec<Record> = select_records(&catalog, package, version)?
        .into_iter()
        .cloned()
        .collect();

    let stage = staging_dir(request_id)?;
    if stage.exists() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    secure_directory(&stage, 0o755)?;
    let total: u64 = records.iter().map(|record| record.artifact.size).sum();
    std::fs::write(stage.join("download-total"), total.to_string())
        .map_err(|error| error.to_string())?;

    let result = install_staged(state, &stage, package, version, &records, dispatch).await;
    let _ = std::fs::remove_dir_all(&stage);
    result
}

async fn install_staged(
    state: &DaemonState,
    stage: &Path,
    package: &str,
    version: &str,
    records: &[Record],
    mut dispatch: impl FnMut() -> Result<(), String>,
) -> Result<Value, String> {
    let http = store::http_client()?;
    let mut prepared = Vec::with_capacity(records.len());

    for record in records {
        let archive = stage.join(format!("{}.tar.gz", record.app_id));
        download_verified_archive(&http, record, &archive).await?;
        let extracted = stage.join(&record.app_id);
        let record_clone = record.clone();
        let extracted_clone = extracted.clone();
        tokio::task::spawn_blocking(move || {
            store::extract_snapshot(&archive, &extracted_clone)?;
            let apps = apps_root();
            let existing = crate::apps::discover(&apps)
                .get(&record_clone.app_id)
                .map(|app| app.dir.clone());
            let install = DirectoryInstall::prepare_at(&extracted_clone, &apps, existing.as_deref())?;
            let preview = install.preview()?;
            record_clone.verify_package(preview.require_verified()?)?;
            Ok::<_, String>(install)
        })
        .await
        .map_err(|error| error.to_string())??;
        prepared.push((record.clone(), extracted));
    }

    let _publication = super::PUBLICATION.lock().await;
    let mut installed_ids = Vec::with_capacity(prepared.len());

    for (record, extracted) in prepared {
        let app_id = record.app_id.clone();
        let package_name = package.to_string();
        let release_version = version.to_string();
        let dispatch = &mut dispatch;
        let publish_app = move |fence: super::MutationFence| async move {
            let id = record.app_id.clone();
            let install = tokio::task::spawn_blocking(move || {
                let apps = apps_root();
                let existing = crate::apps::discover(&apps).get(&id).map(|app| app.dir.clone());
                DirectoryInstall::prepare_at(&extracted, &apps, existing.as_deref())
            })
            .await
            .map_err(|error| error.to_string())??;
            dispatch()?;
            tokio::task::spawn_blocking(move || {
                let _fence = fence;
                let mut verify = |app: &crate::apps::App| {
                    record.verify_package(app.require_verified()?)
                };
                let manifest = install.publish(true, false, &mut verify)?;
                let previous = read_json::<Receipt>(&receipt_path(&record.app_id)).ok();
                let synced_files = sync_desktop_assets(
                    install.destination(),
                    &record.app_id,
                    manifest.desktop.as_ref().map(|desktop| desktop.exec.as_str()),
                    previous.as_ref().map(|receipt| receipt.synced_files.as_slice()).unwrap_or(&[]),
                )?;
                let receipt = Receipt {
                    app_id: record.app_id.clone(),
                    package: package_name,
                    release_version,
                    app_version: record.app_version.clone(),
                    content_digest: record.provenance.content_digest.clone(),
                    synced_files,
                };
                save_receipt(&receipt)?;
                Ok::<_, String>(())
            })
            .await
            .map_err(|error| error.to_string())?
        };

        // Keep Store alive during self-update so it receives the completion status.
        if app_id == "yuos-store" {
            let fence = std::sync::Arc::new(crate::yuosd::app_mutation::fence(&app_id).await?);
            publish_app(fence).await?;
        } else {
            let id = app_id.clone();
            with_mutation(&app_id, |fence| retire_installed(state, &id, fence), publish_app)
                .await?;
        }
        installed_ids.push(app_id);
    }

    Ok(json!({
        "confirmed": true,
        "status": "applied",
        "delivery": "snapshot",
        "package": package,
        "version": version,
        "apps": installed_ids,
    }))
}

/// Unlike the list view, removal must not silently skip an unreadable receipt.
fn removal_receipts(packages: &[&str]) -> Result<Vec<Receipt>, String> {
    let entries = match std::fs::read_dir(installed_dir()) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result.map_err(|error| error.to_string())?,
    };
    let mut targets = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let receipt: Receipt = read_json(&path)?;
        if packages.contains(&receipt.package.as_str()) {
            if receipt.app_id.contains('/')
                || matches!(receipt.app_id.as_str(), "" | "." | "..")
                || path != receipt_path(&receipt.app_id)
            {
                return Err("Snapshot receipt identity does not match its file".into());
            }
            targets.push(receipt);
        }
    }
    targets.sort_by(|a, b| a.app_id.cmp(&b.app_id));
    Ok(targets)
}

fn desktop_roots() -> [&'static Path; 4] {
    [
        Path::new("/usr/local/bin"),
        Path::new("/usr/local/share/applications"),
        Path::new("/usr/local/share/icons/hicolor"),
        Path::new("/usr/local/share/metainfo"),
    ]
}

// Both overlay passes run on blocking workers. Ask dpkg anew for each lookup.
fn owned(path: &Path) -> Result<bool, String> {
    tokio::runtime::Handle::current()
        .block_on(crate::yuosd::packages::query_package_owners(path))
        .map(|owners| !owners.is_empty())
}

/// The caller holds PUBLICATION through verification and cleanup.
pub(crate) async fn plan_overlays(
    request: &str,
    packages: Vec<String>,
) -> Result<Vec<overlay::Cleanup>, String> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let request = request.to_string();
    tokio::task::spawn_blocking(move || {
        let names: Vec<_> = packages.iter().map(|package| base_name(package)).collect();
        removal_receipts(&names)?
            .into_iter()
            .map(|receipt| {
                let path = receipt_path(&receipt.app_id);
                let plan = overlay::plan(&request, &path, &desktop_roots(), &owned)?;
                if plan.app_id != receipt.app_id || plan.package != receipt.package {
                    return Err("Snapshot receipt changed during planning".into());
                }
                Ok(plan)
            })
            .collect()
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) async fn finish_overlays(
    verified: Result<Value, String>,
    plans: Vec<overlay::Cleanup>,
) -> Result<Value, String> {
    finish_with(verified, plans, |plan| {
        overlay::run(plan, &receipt_path(&plan.app_id), &desktop_roots(), &owned)
    }).await
}

async fn finish_with(
    verified: Result<Value, String>,
    plans: Vec<overlay::Cleanup>,
    run: impl Fn(&overlay::Cleanup) -> Result<overlay::Outcome, String> + Copy + Send + 'static,
) -> Result<Value, String> {
    let mut completion = verified?;
    let mut notes = Vec::new();
    for plan in plans {
        let result = tokio::task::spawn_blocking(move || run(&plan)).await;
        let note = match result {
            Ok(Ok(overlay::Outcome::Completed)) => continue,
            Ok(Ok(overlay::Outcome::Superseded)) =>
                "Package removed. Snapshot files changed and were left in place.",
            _ => "Package removed. Snapshot cleanup could not be completed.",
        };
        tracing::warn!("{note}");
        notes.push(note);
    }
    if !notes.is_empty() {
        completion["snapshot_cleanup"] = json!(notes);
    }
    Ok(completion)
}

/// Receipts name packages without the architecture.
fn base_name(package: &str) -> &str {
    package.split_once(':').map_or(package, |(name, _)| name)
}

/// Absent targets need no work. Residual configuration needs APT only for purge.
fn snapshot_only(targets: &[(Option<String>, bool)], purge: bool) -> Result<bool, String> {
    let mut apt = false;
    let mut snapshot = false;
    for (status, receipt) in targets {
        let needs_apt = status.as_ref().is_some_and(|s| {
            !s.ends_with(" ok not-installed") && (purge || !s.ends_with(" ok config-files"))
        });
        apt |= needs_apt;
        snapshot |= !needs_apt && *receipt;
    }
    if apt && snapshot {
        return Err("Please uninstall Debian packages and snapshot-only Apps separately.".into());
    }
    Ok(snapshot)
}

pub(crate) async fn remove_packages(
    state: &DaemonState,
    packages: &[&str],
    purge: bool,
    mut dispatch: impl FnMut() -> Result<(), String>,
) -> Result<Option<Value>, String> {
    let _publication = super::PUBLICATION.lock().await;
    let names: Vec<_> = packages.iter().map(|package| base_name(package)).collect();
    let targets = removal_receipts(&names)?;
    let mut states = Vec::with_capacity(packages.len());
    for (package, name) in packages.iter().zip(&names) {
        let status = crate::yuosd::packages::query_package_status(package).await?;
        let receipt = targets.iter().any(|target| target.package == *name);
        states.push((status.map(|(status, _, _)| status), receipt));
    }
    if !snapshot_only(&states, purge)? {
        return Ok(None);
    }
    let mut removed_apps = Vec::new();
    for receipt in targets {
        let app_id = receipt.app_id.clone();
        let dispatch = &mut dispatch;
        let retire_id = app_id.clone();
        with_mutation(
            &app_id,
            |fence| retire_installed(state, &retire_id, fence),
            move |fence| async move {
                dispatch()?;
                tokio::task::spawn_blocking(move || {
                    let _fence = fence;
                    crate::approvals::app_policy::forget_app(&receipt.app_id)?;
                    remove_files(&receipt, &apps_root(), &receipt_path(&receipt.app_id))
                })
                .await
                .map_err(|error| error.to_string())?
            },
        )
        .await?;
        removed_apps.push(app_id);
    }

    Ok(Some(json!({
        "confirmed": true,
        "status": "applied",
        "delivery": "snapshot",
        "removed": packages,
        "apps": removed_apps,
    })))
}

fn remove_files(receipt: &Receipt, apps: &Path, path: &Path) -> Result<(), String> {
    fn absent_ok(result: std::io::Result<()>) -> Result<(), String> {
        match result {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other.map_err(|error| error.to_string()),
        }
    }
    absent_ok(std::fs::remove_dir_all(apps.join(&receipt.app_id)))?;
    for file in &receipt.synced_files {
        absent_ok(std::fs::remove_file(file))?;
    }
    absent_ok(std::fs::remove_file(path))
}

fn save_receipt(receipt: &Receipt) -> Result<(), String> {
    let dir = installed_dir();
    secure_directory(&dir, 0o755)?;
    let path = receipt_path(&receipt.app_id);
    write_json(&path, receipt)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Mirror the App's bundled `.desktop` files, icons, and launcher wrapper into `/usr/local`.
fn sync_desktop_assets(
    app_dir: &Path,
    app_id: &str,
    desktop_exec: Option<&str>,
    previous_files: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let share_src = app_dir.join("resources/usr/share");
    let mut synced = BTreeSet::new();
    let mut launcher_cmds = BTreeSet::new();

    if share_src.is_dir() {
        // The desktop reads an App's icon again when its desktop entry changes, so that comes last.
        for subdir in ["icons/hicolor", "metainfo", "applications"] {
            let src = share_src.join(subdir);
            if !src.is_dir() {
                continue;
            }
            copy_tree(&src, &Path::new("/usr/local/share").join(subdir), &mut synced)?;
        }
        if let Ok(entries) = std::fs::read_dir(share_src.join("applications")) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                    continue;
                }
                if let Ok(content) = std::fs::read_to_string(&path) {
                    if let Some(cmd) = content
                        .lines()
                        .find_map(|line| line.strip_prefix("Exec="))
                        .and_then(|exec| exec.split_whitespace().next())
                        .filter(|cmd| {
                            !cmd.is_empty()
                                && !cmd.contains('/')
                                && cmd.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                        })
                    {
                        launcher_cmds.insert(cmd.to_string());
                    }
                }
            }
        }
    }

    if let Some(exec_arg) = desktop_exec {
        for cmd in launcher_cmds {
            let wrapper = Path::new("/usr/local/bin").join(&cmd);
            let script = format!("#!/bin/sh\nexec /usr/local/bin/yu app {app_id} {exec_arg} \"$@\"\n");
            crate::agent::util::atomic_write_with_fsync(&wrapper, script.as_bytes())
                .map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
                    .map_err(|error| error.to_string())?;
            }
            synced.insert(wrapper);
        }
    }

    for old in previous_files {
        if !synced.contains(old) {
            let _ = std::fs::remove_file(old);
        }
    }

    Ok(synced.into_iter().collect())
}

fn ensure_public_dir(base: &Path, dst: &Path) -> Result<(), String> {
    let mut current = base.to_path_buf();
    let relative = dst.strip_prefix(base).unwrap_or(dst);
    for component in relative.components() {
        current.push(component);
        std::fs::create_dir_all(&current).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&current, std::fs::Permissions::from_mode(0o755))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path, synced: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    ensure_public_dir(Path::new("/usr/local/share"), dst)?;
    for entry in std::fs::read_dir(src).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&from).map_err(|error| error.to_string())?;
        if meta.is_dir() {
            copy_tree(&from, &to, synced)?;
        } else if meta.is_file() {
            let bytes = std::fs::read(&from).map_err(|error| error.to_string())?;
            crate::agent::util::atomic_write_with_fsync(&to, &bytes)
                .map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o644))
                    .map_err(|error| error.to_string())?;
            }
            synced.insert(to);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!("../../../test/unit/yuosd/app_store/snapshot.rs");
}
