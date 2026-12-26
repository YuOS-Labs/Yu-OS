use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::yuosd::app_store;
use crate::update::debver::Version;

const REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MIN_ATTEMPT_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
struct RefreshState {
    attempt: Option<Instant>,
    checked_at: Option<DateTime<Utc>>,
    error: Option<String>,
}

static REFRESH: tokio::sync::Mutex<RefreshState> = tokio::sync::Mutex::const_new(RefreshState {
    attempt: None,
    checked_at: None,
    error: None,
});

pub(crate) fn spawn_refresh() {
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            match refresh().await {
                Ok(result) if result["error"].is_string() => {
                    tracing::warn!(error = %result["error"], "software index refresh failed");
                }
                Err(error) => tracing::warn!(%error, "software index refresh failed"),
                _ => {}
            }
            tokio::time::sleep(REFRESH_INTERVAL).await;
        }
    });
}

pub(super) async fn refresh() -> Result<Value, String> {
    let mut state = REFRESH
        .try_lock()
        .map_err(|_| "Software indexes are already refreshing")?;
    if state
        .attempt
        .is_none_or(|attempt| attempt.elapsed() >= MIN_ATTEMPT_INTERVAL)
    {
        state.attempt = Some(Instant::now());
        let catalog = tokio::time::timeout(Duration::from_secs(45), app_store::refresh_catalog()).await;
        state.error = match catalog {
            Ok(Ok(_)) => None,
            Ok(Err(error)) => Some(format!("Yu OS Apps: {error}")),
            Err(_) => Some("Yu OS Apps catalog refresh timed out".into()),
        };
        if state.error.is_none() {
            state.checked_at = Some(Utc::now());
        }
    }
    Ok(json!({"checked_at": state.checked_at, "error": state.error}))
}

pub(super) async fn store(owner: u32) -> Result<Value, String> {
    let catalog = tokio::time::timeout(Duration::from_secs(45), app_store::package_catalog())
        .await
        .map_err(|_| "Yu OS Apps catalog request timed out")??;
    let discovery = tokio::task::spawn_blocking(|| {
        let apps = crate::apps::discover_all(&app_store::apps_root());
        let receipts = app_store::snapshot::installed_receipts();
        (apps, receipts)
    })
    .await
    .map_err(|error| error.to_string())?;
    let (discovered, receipts) = discovery;

    // Legacy dpkg versions only supply the display label for preinstalled .deb apps
    // that haven't been updated via snapshot yet.
    let dpkg_versions: BTreeMap<String, String> = match super::execute(
        "/usr/bin/dpkg-query",
        &[
            "--show",
            "--showformat=${binary:Package}\t${db:Status-Status}\t${Version}\n",
        ],
        owner,
    )
    .await
    {
        Ok(output) if output.status.success() => super::installed_result(&output.stdout)
            .ok()
            .and_then(|value| serde_json::from_value(value["versions"].clone()).ok())
            .unwrap_or_default(),
        _ => BTreeMap::new(),
    };

    let architecture = crate::apps::store::architecture();
    let dpkg_version = |package: &str| {
        dpkg_versions
            .get(package)
            .or_else(|| dpkg_versions.get(&format!("{package}:{architecture}")))
            .cloned()
    };
    let mut apps = Vec::new();
    for record in catalog
        .apps
        .iter()
        .filter(|record| record.store_app())
    {
        let package = catalog.apt_package(record)?;
        let release = Version::parse(&record.release_version)?;
        let verified = discovered
            .verified
            .get(&record.app_id)
            .and_then(|app| app.require_verified().ok());
        let (installed, update) = match verified {
            Some(installed_pkg) => {
                let digest = installed_pkg.content_digest();
                let receipt = receipts
                    .get(&record.app_id)
                    .filter(|receipt| receipt.content_digest == digest);
                let current = receipt
                    .map(|receipt| receipt.release_version.clone())
                    .or_else(|| dpkg_version(&package.package))
                    .unwrap_or_else(|| installed_pkg.version().to_string());
                let needs_update = if digest == record.provenance.content_digest {
                    false
                } else {
                    Version::parse(&current).ok().is_none_or(|ver| ver < release)
                };
                (Some(current), needs_update)
            }
            // A damaged App is replaced by its update.
            None => discovered
                .quarantined
                .get(&record.app_id)
                .map(|app| {
                    receipts
                        .get(&record.app_id)
                        .map(|receipt| receipt.release_version.clone())
                        .or_else(|| dpkg_version(&package.package))
                        .unwrap_or_else(|| app.manifest.version.clone())
                })
                .filter(|current| Version::parse(current).ok().is_none_or(|ver| ver < release))
                .map_or((None, false), |current| (Some(current), true)),
        };
        apps.push(json!({
            "id": record.app_id,
            "name": record.display.name,
            "description": record.display.description,
            "package": package.package,
            "released": record.release_version,
            "installed": installed,
            "update": update,
            "size": record.artifact.size,
            "icon": record.display.icon,
        }));
    }
    let checked_at = REFRESH.try_lock().ok().and_then(|state| state.checked_at);
    Ok(json!({"apps": apps, "issued_at": catalog.issued_at, "checked_at": checked_at}))
}
