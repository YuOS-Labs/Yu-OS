//! Closed machine settings adapter for the OS-started Settings instance.

use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::notifications::NotificationService;
use crate::yuosd::protocol::BrokerError;
use crate::yuosd::wire::requests::{SystemSettings, SystemSettingsAction};

static CHANGE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct ModelDownloadState {
    active: bool,
    model_id: String,
    phase: String,
    downloaded_bytes: u64,
    total_bytes: u64,
    error: Option<String>,
    error_kind: Option<String>,
    error_id: u64,
    abort: Option<tokio::task::AbortHandle>,
}

static MODEL_DOWNLOAD: OnceLock<Mutex<ModelDownloadState>> = OnceLock::new();

fn download_slot() -> &'static Mutex<ModelDownloadState> {
    MODEL_DOWNLOAD.get_or_init(|| Mutex::new(ModelDownloadState::default()))
}

pub(super) async fn request(params: Value, owner: u32) -> Result<Value, BrokerError> {
    let request: SystemSettings = serde_json::from_value(params)
        .map_err(|_| BrokerError::execution("Invalid system settings action"))?;
    let action = request.action;
    if matches!(
        action,
        SystemSettingsAction::BatteryChargeStatus
            | SystemSettingsAction::BatteryChargeFull
            | SystemSettingsAction::BatteryChargeAdaptive
            | SystemSettingsAction::BatteryChargeLimit80
    ) {
        if request.account.is_some()
            || request.decision_model.is_some()
            || request.monthly_units.is_some()
            || request.notification_preferences.is_some()
            || request.model_id.is_some()
        {
            return Err(BrokerError::execution("Invalid battery charge settings request"));
        }
        let desired = match action {
            SystemSettingsAction::BatteryChargeStatus => None,
            SystemSettingsAction::BatteryChargeFull => {
                Some(crate::yuosd::battery_charge::ChargeMode::Full)
            }
            SystemSettingsAction::BatteryChargeAdaptive => {
                Some(crate::yuosd::battery_charge::ChargeMode::Adaptive)
            }
            SystemSettingsAction::BatteryChargeLimit80 => {
                Some(crate::yuosd::battery_charge::ChargeMode::Limit80)
            }
            _ => unreachable!(),
        };
        let _change = if desired.is_some() {
            Some(CHANGE.try_lock().map_err(|_| {
                BrokerError::unavailable("Another system settings change is in progress")
            })?)
        } else {
            None
        };
        let status = tokio::task::spawn_blocking(move || {
            crate::yuosd::battery_charge::settings(desired)
        })
        .await
        .map_err(|_| BrokerError::unavailable("Battery charge settings unavailable"))?
        .map_err(BrokerError::execution)?;
        if desired.is_some() {
            crate::provenance::audit(
                "desktop.system_settings",
                serde_json::json!({"owner_uid": owner, "action": action}),
            );
        }
        return serde_json::to_value(status)
            .map_err(|_| BrokerError::execution("Could not read battery charge settings"));
    }
    if matches!(
        action,
        SystemSettingsAction::ModelsStatus
            | SystemSettingsAction::ModelDownload
            | SystemSettingsAction::ModelCancel
            | SystemSettingsAction::ModelRemove
    ) {
        let needs_id = matches!(
            action,
            SystemSettingsAction::ModelDownload | SystemSettingsAction::ModelRemove
        );
        if request.account.is_some()
            || request.decision_model.is_some()
            || request.monthly_units.is_some()
            || request.notification_preferences.is_some()
            || request.model_id.is_some() != needs_id
        {
            return Err(BrokerError::execution("Invalid model settings request"));
        }
        return model_settings(action, request.model_id.as_ref().map(|m| m.as_str()), owner).await;
    }
    if request.model_id.is_some() {
        return Err(BrokerError::execution("Invalid system settings request"));
    }
    if matches!(
        action,
        SystemSettingsAction::NotificationPreferencesStatus
            | SystemSettingsAction::NotificationPreferencesApply
    ) {
        let apply = matches!(action, SystemSettingsAction::NotificationPreferencesApply);
        if request.account.is_some()
            || request.decision_model.is_some()
            || request.monthly_units.is_some()
            || request.notification_preferences.is_some() != apply
        {
            return Err(BrokerError::execution(
                "Invalid notification preferences request",
            ));
        }
        let _change = if apply {
            Some(CHANGE.try_lock().map_err(|_| {
                BrokerError::unavailable("Another system settings change is in progress")
            })?)
        } else {
            None
        };
        let service = crate::notifications::open_default()
            .map_err(|error| BrokerError::execution(error.to_string()))?;
        let preferences = if let Some(preferences) = request.notification_preferences {
            preferences
                .validate()
                .map_err(|error| BrokerError::execution(error.to_string()))?;
            service
                .set_preferences(owner, preferences)
                .map_err(|error| BrokerError::execution(error.to_string()))?
        } else {
            service
                .preferences(owner)
                .map_err(|error| BrokerError::execution(error.to_string()))?
        };
        if apply {
            crate::provenance::audit(
                "desktop.system_settings",
                serde_json::json!({"owner_uid": owner, "action": action}),
            );
        }
        return serde_json::to_value(preferences)
            .map_err(|_| BrokerError::execution("Could not read notification preferences"));
    }
    if request.notification_preferences.is_some() {
        return Err(BrokerError::execution("Invalid system settings request"));
    }
    if matches!(action, SystemSettingsAction::AiBudgetStatus | SystemSettingsAction::AiBudgetApply) {
        let apply = matches!(action, SystemSettingsAction::AiBudgetApply);
        if request.account.is_some()
            || request.decision_model.is_some()
            || request.monthly_units.is_some() != apply
            || request.monthly_units.is_some_and(|units| units > i64::MAX as u64)
        {
            return Err(BrokerError::execution("Invalid AI budget settings request"));
        }
        let state = crate::ai::user_budget::settings(owner, request.monthly_units)
            .map_err(BrokerError::execution)?;
        if apply {
            crate::provenance::audit(
                "desktop.system_settings",
                serde_json::json!({"owner_uid": owner, "action": action}),
            );
        }
        return serde_json::to_value(state).map_err(|_| BrokerError::execution("Could not read AI budget settings"));
    }
    if request.monthly_units.is_some() {
        return Err(BrokerError::execution("Invalid system settings request"));
    }
    if matches!(
        action,
        SystemSettingsAction::DecisionStatus
            | SystemSettingsAction::DecisionApply
            | SystemSettingsAction::DecisionTest
            | SystemSettingsAction::DecisionReset
    ) {
        if request.account.is_some()
            || request.decision_model.is_some() != matches!(action, SystemSettingsAction::DecisionApply)
        {
            return Err(BrokerError::execution("Invalid decision model settings request"));
        }
        return decision_settings(action, request.decision_model.as_ref().map(|model| model.as_str()), owner).await;
    }
    let has_account = matches!(
        action,
        SystemSettingsAction::CreateUser | SystemSettingsAction::SetUserPassword
    );
    if request.account.is_some() != has_account || request.decision_model.is_some() {
        return Err(BrokerError::execution("Invalid account settings request"));
    }
    let _change = if matches!(action, SystemSettingsAction::Status) {
        None
    } else {
        Some(CHANGE.try_lock().map_err(|_| {
            BrokerError::unavailable("Another system settings change is in progress")
        })?)
    };
    let name = serde_json::to_value(action).expect("system settings action is serializable");
    let name = name.as_str().expect("system settings action is a string");
    let output = tokio::time::timeout(Duration::from_secs(105), async {
        let mut child = tokio::process::Command::new("/usr/libexec/yuos-system-settings")
            .arg(name)
            .arg(owner.to_string())
            .env_clear()
            .env("LANG", "C.UTF-8")
            .env("PATH", "/usr/sbin:/usr/bin")
            .stdin(if has_account { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(account) = request.account {
            let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&account).map_err(std::io::Error::other)?);
            child.stdin.take().expect("account stdin").write_all(&bytes).await?;
        }
        child.wait_with_output().await
    })
    .await
    .map_err(|_| {
        BrokerError::unavailable("System settings result is unconfirmed; refresh the page")
    })?
    .map_err(|_| BrokerError::unavailable("Install the matching Yu OS Desktop package"))?;
    if output.status.code() == Some(3) {
        return Err(BrokerError::authorization(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    if !output.status.success() {
        return Err(BrokerError::execution(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let state = serde_json::from_slice(&output.stdout)
        .map_err(|_| BrokerError::unavailable("Could not read the confirmed system settings"))?;
    if !matches!(action, SystemSettingsAction::Status) {
        crate::provenance::audit(
            "desktop.system_settings",
            serde_json::json!({"owner_uid": owner, "action": name}),
        );
    }
    Ok(state)
}

async fn decision_settings(
    action: SystemSettingsAction,
    model: Option<&str>,
    owner: u32,
) -> Result<Value, BrokerError> {
    use crate::model::tasks::decision::{validate_model_alias, LOCAL_PROVIDER};

    let mut args = vec!["agent", "setup", "decision"];
    let mutation = match (action, model) {
        (SystemSettingsAction::DecisionStatus, None) => {
            args.push("--status");
            false
        }
        (SystemSettingsAction::DecisionTest, None) => {
            args.push("test");
            false
        }
        (SystemSettingsAction::DecisionApply, Some(model)) => {
            validate_model_alias(model).map_err(BrokerError::execution)?;
            args.extend(["apply", "--provider", LOCAL_PROVIDER, "--model", model]);
            true
        }
        (SystemSettingsAction::DecisionReset, None) => {
            args.push("--reset");
            true
        }
        _ => return Err(BrokerError::execution("Invalid decision model settings action")),
    };
    let _change = if mutation {
        Some(CHANGE.try_lock().map_err(|_| {
            BrokerError::unavailable("Another system settings change is in progress")
        })?)
    } else {
        None
    };
    let home = crate::paths::verified_home_for_uid(owner).map_err(BrokerError::authorization)?;
    let (group, _) = crate::yuosd::client_identity::owner_groups(owner)
        .map_err(BrokerError::authorization)?;
    let parent = unsafe { libc::getpid() };
    let mut command = tokio::process::Command::new("/usr/local/bin/yu");
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LANG", "C.UTF-8")
        .env("HOME", home)
        .current_dir("/")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    unsafe {
        command.pre_exec(move || {
            crate::agentd::spawn::mark_inherited_descriptors_cloexec_except(3, -1);
            if owner == 0
                || libc::setgroups(0, std::ptr::null()) != 0
                || libc::setgid(group) != 0
                || libc::setuid(owner) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent
            {
                return Err(std::io::Error::other("Could not isolate owner model setup"));
            }
            Ok(())
        });
    }
    let output = tokio::time::timeout(Duration::from_secs(35), command.output())
        .await
        .map_err(|_| BrokerError::unavailable("Decision setup result is unconfirmed; refresh the page"))?
        .map_err(|_| BrokerError::unavailable("Could not start the owner Decision setup"))?;
    if !output.status.success() || output.stdout.len() > 4096 {
        return Err(BrokerError::execution("Could not complete Decision setup"));
    }
    let state: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| BrokerError::unavailable("Could not read the Decision setup result"))?;
    if state["modality"] != "decision" || mutation && state["ok"] != true {
        return Err(BrokerError::unavailable("Decision setup did not confirm the requested state"));
    }
    if mutation {
        crate::provenance::audit(
            "desktop.system_settings",
            serde_json::json!({"owner_uid": owner, "action": action}),
        );
    }
    Ok(state)
}

fn models_state_json(owner: u32) -> Result<Value, BrokerError> {
    let home =
        crate::yuosd::system_caps::verified_owner_home(owner).map_err(BrokerError::execution)?;
    let mut state = crate::model::catalog::status_json_for_owner_home(Some(&home));
    let dl = download_slot()
        .lock()
        .map(|s| {
            json!({
                "active": s.active,
                "model_id": s.model_id,
                "phase": s.phase,
                "downloaded_bytes": s.downloaded_bytes,
                "total_bytes": s.total_bytes,
                "error": s.error,
                "error_kind": s.error_kind,
                "error_id": s.error_id,
            })
        })
        .unwrap_or_else(|_| json!({"active": false}));
    if let Some(obj) = state.as_object_mut() {
        obj.insert("download".into(), dl);
    }
    Ok(state)
}

async fn download_model_for_owner(
    id: &str,
    owner: u32,
    home: &std::path::Path,
) -> Result<(), crate::model::catalog::DownloadFailure> {
    let (group, _) = crate::yuosd::client_identity::owner_groups(owner).map_err(|detail| {
        crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail,
        }
    })?;
    let parent = unsafe { libc::getpid() };
    let mut command = tokio::process::Command::new("/usr/local/bin/yu");
    command
        .args(["--json", "model", "download", id, "--progress-events"])
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("HOME", home)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    unsafe {
        command.pre_exec(move || {
            crate::agentd::spawn::mark_inherited_descriptors_cloexec_except(3, -1);
            if owner == 0
                || libc::setgroups(0, std::ptr::null()) != 0
                || libc::setgid(group) != 0
                || libc::setuid(owner) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent
            {
                return Err(std::io::Error::other(
                    "Could not isolate owner model download",
                ));
            }
            Ok(())
        });
    }

    let mut child = command
        .spawn()
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: format!("Could not start owner model download: {error}"),
        })?;
    let stdout = child.stdout.take().expect("piped model download stdout");
    let stdout_task = tokio::spawn(async move {
        let mut output = Vec::new();
        BufReader::new(stdout).read_to_end(&mut output).await?;
        Ok::<_, std::io::Error>(output)
    });
    let stderr = child.stderr.take().expect("piped model download stderr");
    let mut lines = BufReader::new(stderr).lines();
    while let Some(line) =
        lines
            .next_line()
            .await
            .map_err(|error| crate::model::catalog::DownloadFailure {
                kind: "unknown",
                detail: format!("Could not read model download progress: {error}"),
            })?
    {
        let Some(progress) = line.strip_prefix("YUOS_MODEL_PROGRESS\t") else {
            continue;
        };
        let mut fields = progress.split('\t');
        let (Some(phase), Some(done), Some(total)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Ok(done), Ok(total)) = (done.parse::<u64>(), total.parse::<u64>()) else {
            continue;
        };
        if let Ok(mut state) = download_slot().lock() {
            if state.active {
                state.phase = phase.to_string();
                state.downloaded_bytes = done;
                if total > 0 {
                    state.total_bytes = total;
                }
            }
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: format!("Could not wait for model download: {error}"),
        })?;
    let output = stdout_task
        .await
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: format!("Model download output task failed: {error}"),
        })?
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: format!("Could not read model download result: {error}"),
        })?;
    if status.success() {
        return Ok(());
    }
    let detail = serde_json::from_slice::<Value>(&output)
        .ok()
        .and_then(|value| {
            ["error", "details", "message"]
                .iter()
                .find_map(|key| value.get(*key).and_then(Value::as_str).map(str::to_string))
        })
        .unwrap_or_else(|| format!("Model download exited with status {status}"));
    Err(crate::model::catalog::DownloadFailure {
        kind: "unknown",
        detail,
    })
}

async fn model_settings(
    action: SystemSettingsAction,
    model_id: Option<&str>,
    owner: u32,
) -> Result<Value, BrokerError> {
    match action {
        SystemSettingsAction::ModelsStatus => models_state_json(owner),
        SystemSettingsAction::ModelDownload => {
            let id = model_id.ok_or_else(|| BrokerError::execution("Missing model_id"))?;
            let entry = crate::model::catalog::find(id)
                .ok_or_else(|| BrokerError::execution(format!("Unknown model: {id}")))?;
            let home = crate::yuosd::system_caps::verified_owner_home(owner)
                .map_err(BrokerError::execution)?;
            if crate::model::catalog::is_installed_for_owner(entry, &home) {
                return models_state_json(owner);
            }
            let id_owned = entry.id.to_string();
            let home_owned = home.clone();
            {
                let mut dl = download_slot()
                    .lock()
                    .map_err(|_| BrokerError::unavailable("Model download state unavailable"))?;
                if dl.active {
                    return Err(BrokerError::unavailable(
                        "Another model download is already in progress",
                    ));
                }
                dl.active = true;
                dl.model_id = id_owned.clone();
                dl.phase = "engine".to_string();
                dl.downloaded_bytes = 0;
                dl.total_bytes = entry.total_size_bytes();
                dl.error = None;
                dl.error_kind = None;
                dl.abort = None;
            }
            crate::provenance::audit(
                "desktop.system_settings",
                json!({"owner_uid": owner, "action": action, "model_id": entry.id}),
            );
            let task = tokio::spawn(async move {
                let res = download_model_for_owner(&id_owned, owner, &home_owned).await;
                if let Ok(mut dl) = download_slot().lock() {
                    if !dl.active {
                        return;
                    }
                    dl.active = false;
                    dl.abort = None;
                    match res {
                        Ok(_) => {
                            dl.phase.clear();
                            dl.error = None;
                            dl.error_kind = None;
                        }
                        Err(err) => {
                            dl.phase.clear();
                            dl.error_kind = Some(err.kind.to_string());
                            dl.error = Some(err.detail);
                            dl.error_id = dl.error_id.saturating_add(1);
                        }
                    }
                }
            });
            if let Ok(mut dl) = download_slot().lock() {
                if dl.active {
                    dl.abort = Some(task.abort_handle());
                } else {
                    task.abort();
                }
            }
            models_state_json(owner)
        }
        SystemSettingsAction::ModelCancel => {
            if let Ok(mut dl) = download_slot().lock() {
                if let Some(handle) = dl.abort.take() {
                    handle.abort();
                }
                dl.active = false;
                dl.phase.clear();
                dl.downloaded_bytes = 0;
                dl.error = None;
                dl.error_kind = None;
            }
            crate::provenance::audit(
                "desktop.system_settings",
                json!({"owner_uid": owner, "action": action}),
            );
            models_state_json(owner)
        }
        SystemSettingsAction::ModelRemove => {
            let id = model_id.ok_or_else(|| BrokerError::execution("Missing model_id"))?;
            let entry = crate::model::catalog::find(id)
                .ok_or_else(|| BrokerError::execution(format!("Unknown model: {id}")))?;
            if !crate::model::catalog::is_installed(entry) {
                return Err(BrokerError::execution(
                    "Model is not installed in the system model directory",
                ));
            }
            if let Ok(dl) = download_slot().lock() {
                if dl.active && dl.model_id == id {
                    return Err(BrokerError::unavailable(
                        "Cannot remove a model while it is downloading",
                    ));
                }
            }
            crate::model::catalog::remove(id).map_err(BrokerError::execution)?;
            crate::provenance::audit(
                "desktop.system_settings",
                json!({"owner_uid": owner, "action": action, "model_id": id}),
            );
            models_state_json(owner)
        }
        _ => Err(BrokerError::execution("Invalid model settings action")),
    }
}
