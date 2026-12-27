//! Closed machine settings adapter for the OS-started Settings instance.

use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::i18n::{current_locale, tr, translate, LocalizedStr};
use crate::notifications::NotificationService;
use crate::yuosd::protocol::BrokerError;
use crate::yuosd::wire::requests::{SystemSettings, SystemSettingsAction};
use crate::yuosd::{check_in, crash_reports};

static CHANGE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What `yuos-system-settings` and the tools it runs report to a person. They
/// print English, which the journal and the saved update state keep.
const HELPER_MESSAGES: &[LocalizedStr] = &[
    LocalizedStr::new("The system did not confirm the action").zh("系统没有确认此操作"),
    LocalizedStr::new("An active, unlocked local desktop is required").zh("需要一个正在使用且未锁定的本地桌面"),
    LocalizedStr::new("Administrator authentication is required").zh("需要管理员身份验证"),
    LocalizedStr::new("The authenticated desktop session subscriber is unavailable")
        .zh("已验证的桌面会话程序不可用"),
    LocalizedStr::new("The desktop session changed").zh("桌面会话已更改"),
    LocalizedStr::new("Invalid username").zh("用户名无效"),
    LocalizedStr::new("Enter a non-empty password of up to 256 bytes").zh("请输入不超过 256 字节的非空密码"),
    LocalizedStr::new("Invalid new user details").zh("新用户的信息无效"),
    LocalizedStr::new("That username or home directory already exists").zh("该用户名或个人文件夹已存在"),
    LocalizedStr::new("Account was created but could not be verified; refresh Users")
        .zh("账户已创建，但无法验证；请刷新“用户”"),
    LocalizedStr::new("The selected local account changed; refresh Users").zh("所选的本地账户已更改；请刷新“用户”"),
    LocalizedStr::new("The account was created but its password was not confirmed. Refresh Users.")
        .zh("账户已创建，但其密码未确认。请刷新“用户”。"),
    LocalizedStr::new("The password was not confirmed. Check the password policy.")
        .zh("密码未确认。请检查密码策略。"),
    LocalizedStr::new("The password outcome could not be verified; refresh Users")
        .zh("无法验证密码更改的结果；请刷新“用户”"),
    LocalizedStr::new("this account is not eligible for automatic login").zh("此账户不能使用自动登录"),
    LocalizedStr::new("greetd already has a manually configured initial session")
        .zh("greetd 已有手动配置的初始会话"),
    LocalizedStr::new("Enable automatic updates before automatic restart").zh("请先开启自动更新，再开启自动重启"),
    LocalizedStr::new("Check the signed Yu OS channel before preparing updates")
        .zh("请先检查已签名的 Yu OS 频道，再准备更新"),
    LocalizedStr::new("See the Yu OS update service journal for details")
        .zh("请查看 Yu OS 更新服务的日志了解详情"),
    LocalizedStr::new("The signed Yu OS APT channel is not configured").zh("尚未配置已签名的 Yu OS APT 频道"),
    LocalizedStr::new("No checked updates are available").zh("没有已检查的可用更新"),
    LocalizedStr::new("Some software has not finished installing. Try again later, or uninstall it.")
        .zh("有软件还没有安装完成。请稍后重试，或将其卸载。"),
    LocalizedStr::new("An installed version or package hold changed; check again")
        .zh("已安装的版本或软件包的保留状态已更改；请重新检查"),
    LocalizedStr::new("This update needs a separate administrator APT transaction")
        .zh("此更新需要由管理员单独执行 APT 事务"),
    LocalizedStr::new("The APT plan changes packages outside the checked Yu OS release")
        .zh("APT 计划会更改已检查的 Yu OS 版本以外的软件包"),
    LocalizedStr::new("The signed APT index did not supply an archive hash")
        .zh("已签名的 APT 索引没有提供归档的哈希值"),
    LocalizedStr::new("The signed APT index did not supply all selected archives")
        .zh("已签名的 APT 索引没有提供所有选定的归档"),
    LocalizedStr::new("APT did not materialize a regular archive of the expected size")
        .zh("APT 没有生成大小符合预期的普通归档文件"),
    LocalizedStr::new("An offline update is already scheduled").zh("已安排离线更新"),
    LocalizedStr::new("No offline Yu OS update is ready").zh("没有就绪的 Yu OS 离线更新"),
    LocalizedStr::new("Other users are signed in; restart after they have signed out")
        .zh("其他用户已登录；请在他们退出登录后重启"),
    LocalizedStr::new("The system blocked the restart. Check for apps preventing restart.")
        .zh("系统阻止了重启。请检查是否有 App 阻止重启。"),
    LocalizedStr::new("The prepared update has no confirmed download").zh("已准备的更新没有已确认的下载"),
    LocalizedStr::new("APT did not confirm the intended installed versions").zh("APT 没有确认预期安装的版本"),
    LocalizedStr::new("No saved previous Yu OS version is available for rollback")
        .zh("没有已存储的旧版 Yu OS 可供回滚"),
    LocalizedStr::new("Saved rollback metadata is invalid").zh("已存储的回滚元数据无效"),
    LocalizedStr::new("Saved rollback metadata is missing").zh("缺少已存储的回滚元数据"),
    LocalizedStr::new("APT did not confirm the rolled-back package versions")
        .zh("APT 没有确认回滚后的软件包版本"),
];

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
                BrokerError::unavailable(tr(
                    "Another system settings change is in progress",
                    "另一项系统设置更改正在进行中",
                ))
            })?)
        } else {
            None
        };
        let status = tokio::task::spawn_blocking(move || {
            crate::yuosd::battery_charge::settings(desired)
        })
        .await
        .map_err(|_| BrokerError::unavailable(tr(
            "Battery charge settings unavailable",
            "电池充电设置不可用",
        )))?
        .map_err(BrokerError::execution)?;
        if desired.is_some() {
            crate::provenance::audit(
                "desktop.system_settings",
                serde_json::json!({"owner_uid": owner, "action": action}),
            );
        }
        return serde_json::to_value(status)
            .map_err(|_| BrokerError::execution(tr(
                "Could not read battery charge settings",
                "无法读取电池充电设置",
            )));
    }
    type Switch = (fn() -> bool, fn(bool) -> std::io::Result<()>);
    const CHECK_IN: Switch = (check_in::enabled, check_in::set_enabled);
    const CRASH_REPORTS: Switch = (crash_reports::enabled, crash_reports::set_enabled);
    let switch = match action {
        SystemSettingsAction::CheckInStatus => Some((CHECK_IN, None)),
        SystemSettingsAction::EnableCheckIn => Some((CHECK_IN, Some(true))),
        SystemSettingsAction::DisableCheckIn => Some((CHECK_IN, Some(false))),
        SystemSettingsAction::CrashReportsStatus => Some((CRASH_REPORTS, None)),
        SystemSettingsAction::EnableCrashReports => Some((CRASH_REPORTS, Some(true))),
        SystemSettingsAction::DisableCrashReports => Some((CRASH_REPORTS, Some(false))),
        _ => None,
    };
    if let Some(((enabled, set_enabled), change)) = switch {
        if request.account.is_some()
            || request.decision_model.is_some()
            || request.monthly_units.is_some()
            || request.notification_preferences.is_some()
            || request.model_id.is_some()
        {
            return Err(BrokerError::execution("Invalid switch request"));
        }
        if let Some(on) = change {
            set_enabled(on).map_err(|error| {
                BrokerError::execution(tr(
                    format!("Could not save the setting: {error}"),
                    format!("无法存储此设置：{error}"),
                ))
            })?;
            crate::provenance::audit(
                "desktop.system_settings",
                serde_json::json!({"owner_uid": owner, "action": action}),
            );
        }
        return Ok(json!({ "enabled": enabled() }));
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
                BrokerError::unavailable(tr(
                    "Another system settings change is in progress",
                    "另一项系统设置更改正在进行中",
                ))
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
            .map_err(|_| BrokerError::execution(tr(
                "Could not read notification preferences",
                "无法读取通知偏好设置",
            )));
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
        return serde_json::to_value(state).map_err(|_| BrokerError::execution(tr(
            "Could not read AI budget settings",
            "无法读取 AI 额度设置",
        )));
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
            BrokerError::unavailable(tr(
                "Another system settings change is in progress",
                "另一项系统设置更改正在进行中",
            ))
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
        BrokerError::unavailable(tr(
            "System settings result is unconfirmed; refresh the page",
            "系统设置的结果未确认；请刷新页面",
        ))
    })?
    .map_err(|_| BrokerError::unavailable(tr(
        "Install the matching Yu OS Desktop package",
        "请安装匹配的 Yu OS Desktop 软件包",
    )))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let error = translate(stderr.trim(), HELPER_MESSAGES, current_locale());
    if output.status.code() == Some(3) {
        return Err(BrokerError::authorization(error));
    }
    if !output.status.success() {
        return Err(BrokerError::execution(error));
    }
    let mut state: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| BrokerError::unavailable(tr(
            "Could not read the confirmed system settings",
            "无法读取已确认的系统设置",
        )))?;
    if let Some(Value::String(error)) = state.pointer_mut("/updates/error") {
        *error = translate(error, HELPER_MESSAGES, current_locale()).to_string();
    }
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
            BrokerError::unavailable(tr(
                "Another system settings change is in progress",
                "另一项系统设置更改正在进行中",
            ))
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
        .map_err(|_| BrokerError::unavailable(tr(
            "Decision setup result is unconfirmed; refresh the page",
            "决策模型设置的结果未确认；请刷新页面",
        )))?
        .map_err(|_| BrokerError::unavailable(tr(
            "Could not start the owner Decision setup",
            "无法启动所有者的决策模型设置",
        )))?;
    if !output.status.success() || output.stdout.len() > 4096 {
        return Err(BrokerError::execution(tr(
            "Could not complete Decision setup",
            "无法完成决策模型设置",
        )));
    }
    let state: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| BrokerError::unavailable(tr(
            "Could not read the Decision setup result",
            "无法读取决策模型设置的结果",
        )))?;
    if state["modality"] != "decision" || mutation && state["ok"] != true {
        return Err(BrokerError::unavailable(tr(
            "Decision setup did not confirm the requested state",
            "决策模型设置没有确认所请求的状态",
        )));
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
            detail: tr(
                format!("Could not start owner model download: {error}"),
                format!("无法开始下载所有者的模型：{error}"),
            ),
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
                detail: tr(
                    format!("Could not read model download progress: {error}"),
                    format!("无法读取模型下载进度：{error}"),
                ),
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
            detail: tr(
                format!("Could not wait for model download: {error}"),
                format!("无法等待模型下载完成：{error}"),
            ),
        })?;
    let output = stdout_task
        .await
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: tr(
                format!("Model download output task failed: {error}"),
                format!("读取模型下载输出的任务失败：{error}"),
            ),
        })?
        .map_err(|error| crate::model::catalog::DownloadFailure {
            kind: "unknown",
            detail: tr(
                format!("Could not read model download result: {error}"),
                format!("无法读取模型下载结果：{error}"),
            ),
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
        .unwrap_or_else(|| tr(
            format!("Model download exited with status {status}"),
            format!("模型下载已退出，状态为 {status}"),
        ));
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
                .ok_or_else(|| BrokerError::execution(tr(
                    format!("Unknown model: {id}"),
                    format!("未知模型：{id}"),
                )))?;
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
                    .map_err(|_| BrokerError::unavailable(tr(
                        "Model download state unavailable",
                        "模型下载状态不可用",
                    )))?;
                if dl.active {
                    return Err(BrokerError::unavailable(
                        tr("Another model download is already in progress", "另一个模型正在下载"),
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
                .ok_or_else(|| BrokerError::execution(tr(
                    format!("Unknown model: {id}"),
                    format!("未知模型：{id}"),
                )))?;
            if !crate::model::catalog::is_installed(entry) {
                return Err(BrokerError::execution(
                    tr(
                        "Model is not installed in the system model directory",
                        "此模型未安装在系统模型目录中",
                    ),
                ));
            }
            if let Ok(dl) = download_slot().lock() {
                if dl.active && dl.model_id == id {
                    return Err(BrokerError::unavailable(
                        tr(
                            "Cannot remove a model while it is downloading",
                            "无法移除正在下载的模型",
                        ),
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
