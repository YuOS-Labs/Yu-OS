//! OS App-permission service; capability and owner binding are independent of UI identity.
use serde_json::{json, Value};

use super::{authority::Decision, client_identity::ClientIdentity};
use crate::approvals::{self, app_policy};
use crate::caps::{AppPermission, Cap, PermissionTier, Scope, Verb, ALL_APP_PERMISSIONS};
use crate::i18n::{Locale, LocalizedStr};

fn coarse_permission_from_params(params: &Value) -> Option<AppPermission> {
    params
        .get("permission")
        .and_then(Value::as_str)
        .or_else(|| params.get("permission_id").and_then(Value::as_str))
        .and_then(AppPermission::parse)
}

/// Would this request turn a permission or an App call on?
///
/// `set` counts only with an explicit `enabled: true`; without a boolean it
/// is refused later as malformed and changes nothing.
pub(super) fn widens_app_authority(action: &str, params: &Value) -> bool {
    match action {
        "allow" | "grant" | "enable" => true,
        "set" => params.get("enabled").and_then(Value::as_bool) == Some(true),
        _ => false,
    }
}

fn build_by_permission_catalog(
    uid: u32,
    discovered: &crate::apps::Discovery,
    locale: Locale,
) -> Result<Vec<Value>, String> {
    let all_choices = app_policy::all_owner_coarse_choices(uid).unwrap_or_default();
    let mut catalog = Vec::with_capacity(ALL_APP_PERMISSIONS.len());
    for &perm in ALL_APP_PERMISSIONS {
        let mut app_entries = Vec::new();
        for (app_id, app) in &discovered.verified {
            let protected_invitation = perm == AppPermission::CalendarInvitations
                && super::calendar_invitations::source_tool(&app.manifest).is_some();
            if !protected_invitation && app
                .require_verified()
                .is_ok_and(|p| super::preinstalled::approved(p))
            {
                continue;
            }
            let declared = app.manifest.effective_permissions().contains(&perm);
            let explicit = all_choices
                .get(app_id)
                .and_then(|map| map.get(&perm))
                .copied();
            if !declared && explicit.is_none() {
                continue;
            }
            let state = app_policy::effective_coarse_state(uid, app_id, perm)?;
            app_entries.push(json!({
                "app_id": app_id,
                "name": app.manifest.name,
                "version": app.manifest.version,
                "trust": app.trust_label(),
                "declared": declared,
                "enabled": state.is_enabled(),
                "state": state.as_str(),
            }));
        }
        catalog.push(json!({
            "permission": perm.as_str(),
            "permission_id": perm.as_str(),
            "label": perm.label().get(locale),
            "description": perm.description().get(locale),
            "tier": perm.tier().as_str(),
            "apps": app_entries,
        }));
    }
    Ok(catalog)
}

fn coarse_app_permissions_view(
    uid: u32,
    app: &crate::apps::App,
    locale: Locale,
) -> Result<Vec<Value>, String> {
    let effective = app.manifest.effective_permissions();
    let choices = app_policy::coarse_choices(uid, &app.manifest.id)?;
    let mut perms: std::collections::BTreeSet<AppPermission> = effective.into_iter().collect();
    for &perm in choices.keys() {
        perms.insert(perm);
    }
    let mut out = Vec::with_capacity(perms.len());
    for perm in perms {
        let state = app_policy::effective_coarse_state(uid, &app.manifest.id, perm)?;
        out.push(json!({
            "permission": perm.as_str(),
            "permission_id": perm.as_str(),
            "label": perm.label().get(locale),
            "description": perm.description().get(locale),
            "tier": perm.tier().as_str(),
            "target": perm.label().get(locale),
            "manageable": true,
            "enabled": state.is_enabled(),
            "state": state.as_str(),
        }));
    }
    Ok(out)
}

fn app_calls_view(uid: u32, app: &crate::apps::App) -> Result<Vec<Value>, String> {
    let builtin = app
        .require_verified()
        .is_ok_and(|package| super::preinstalled::approved(package));
    let saved_calls = app_policy::app_call_choices(uid, &app.manifest.id)?;
    let mut call_targets: std::collections::BTreeSet<String> =
        app.manifest.app_calls.iter().cloned().collect();
    for target in saved_calls.keys() {
        call_targets.insert(target.clone());
    }
    Ok(call_targets
        .into_iter()
        .map(|target| {
            let (enabled, state_str) = match saved_calls.get(&target).copied() {
                Some(true) => (true, "granted"),
                Some(false) => (false, "revoked"),
                None if builtin => (true, "granted"),
                None => (false, "ask"),
            };
            json!({
                "target": target,
                "declared": app.manifest.app_calls.contains(&target),
                "manageable": true,
                "enabled": enabled,
                "state": state_str,
            })
        })
        .collect())
}

#[cfg(target_os = "linux")]
pub(super) async fn owner_settings(
    params: Value,
    uid: u32,
    home: &std::path::Path,
    state: &super::state::DaemonState,
) -> Result<Value, String> {
    use crate::i18n::{current_locale, tr};

    let action = super::permissions::required_string(&params, "action")?;
    if matches!(action.as_str(), "overview" | "by_permission") {
        let root = std::path::PathBuf::from(
            std::env::var("YUOS_APPS_DIR").unwrap_or_else(|_| "/usr/lib/yuos/apps".into()),
        );
        let discovered = crate::apps::discover_all(&root);
        let permissions = build_by_permission_catalog(uid, &discovered, current_locale())?;
        return Ok(json!({ "permissions": permissions }));
    }
    let app_id = super::permissions::required_string(&params, "app_id")?;
    validate_app_id(&app_id)?;
    crate::paths::with_user_override(uid, home.to_path_buf(), async move {
        let show = matches!(action.as_str(), "show_choices" | "show");
        if !show && matches!(app_id.as_str(), "yuos-settings" | "desktop-shell") {
            return Err(tr(
                "The system Settings window and desktop do not take App permission choices.",
                "系统的“设置”窗口和桌面不接受 App 权限选择。",
            ).into());
        }
        let fence = if show { None } else {
            Some(std::sync::Arc::new(super::app_mutation::fence_owner(&app_id, uid).await?))
        };
        let (app, _package_lock) = permission_app(&app_id)?;
        let package = app.require_verified()?;
        let binding = crate::provenance::runtime::PackageRef::of(package);
        app_policy::settle_publisher(uid, &binding)?;
        // The revision names everything the page shows: the verified
        // package and every saved answer, App calls included.
        let answers = app_policy::answers_digest(uid, &app_id)?;
        let revision = crate::crypto::sha256_hex(
            &serde_json::to_vec(&(&binding, &answers))
                .map_err(|error| error.to_string())?,
        );
        if show {
            let permissions = coarse_app_permissions_view(uid, &app, current_locale())?;
            let app_calls = app_calls_view(uid, &app)?;
            return Ok(json!({
                "app_id": app_id,
                "permissions": permissions,
                "app_calls": app_calls,
                "revision": revision,
            }));
        }
        // Turning something on always names the revision the owner was
        // shown, and applies only while that revision is still current: the
        // package and the saved answers on screen must be the ones being
        // widened. A denial or revocation is never held back by a stale view.
        let stale = || tr(
            "This App's permissions changed. Review them again before choosing.",
            "此 App 的权限已变化。请重新查看后再选择。",
        );
        let widening = widens_app_authority(action.as_str(), &params);
        if widening && params.get("revision").and_then(Value::as_str) != Some(revision.as_str()) {
            return Err(stale().into());
        }
        let shown = widening.then_some(answers.as_str());
        if let Some(target) = params.get("app_call").and_then(Value::as_str) {
            let allowed = match action.as_str() {
                "allow" | "grant" | "enable" => true,
                "deny" | "revoke" | "disable" => false,
                "set" => params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .ok_or("set requires boolean `enabled`")?,
                _ => return Err(tr("Invalid App call permission choice.", "App 调用权限的选项无效。").into()),
            };
            if !app_policy::set_settings_choice(
                uid, &app_id, app_policy::SettingsChoice::AppCall(target), allowed, shown,
            )? {
                return Err(stale().into());
            }
            crate::provenance::audit("app.call_permission_changed", json!({
                "owner_uid": uid,
                "app_id": app_id,
                "target": target,
                "allowed": allowed,
            }));
            let fence = fence.expect("permission changes are fenced");
            super::authority::authority().revoke_app(uid, &app_id);
            super::app_store::retire_for_owner(state, &app_id, uid, fence)
                .await
                .map_err(still_running)?;
            return Ok(json!({
                "app_id": app_id,
                "app_call": target,
                "enabled": allowed,
            }));
        }
        let perm = coarse_permission_from_params(&params)
            .ok_or_else(|| tr("This permission is not available for the current app.", "此权限不适用于当前 App。"))?;
        let allowed = match action.as_str() {
            "allow" | "grant" | "enable" => true,
            "deny" | "revoke" | "disable" => false,
            "set" => params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or("set requires boolean `enabled`")?,
            _ => return Err(tr("Invalid App permission choice.", "App 权限的选项无效。").into()),
        };
        if !app_policy::set_settings_choice(
            uid, &app_id, app_policy::SettingsChoice::Permission(perm), allowed, shown,
        )? {
            return Err(stale().into());
        }
        crate::provenance::audit("app.permission_changed", json!({
            "owner_uid": uid,
            "app_id": app_id,
            "publisher": binding.publisher_key_id,
            "permission": perm.as_str(),
            "allowed": allowed,
        }));
        let fence = fence.expect("permission changes are fenced");
        super::authority::authority().revoke_app(uid, &app_id);
        super::app_store::retire_for_owner(state, &app_id, uid, fence)
            .await
            .map_err(still_running)?;
        Ok(json!({
            "app_id": app_id,
            "permission": perm.as_str(),
            "permission_id": perm.as_str(),
            "enabled": allowed,
        }))
    }).await
}

/// A window keeps its files, network and clipboard until it closes, whatever
/// happens to its grants.
#[cfg(target_os = "linux")]
async fn close_windows(uid: u32, app_id: &str) -> Result<(), String> {
    let app = app_id.to_string();
    super::gui::retirement::wait(
        std::time::Instant::now() + std::time::Duration::from_secs(5),
        move |deadline| super::gui::retire_app(uid, &app, deadline),
    )
    .await
    .map_err(|error| format!("The App permission changed but its window did not close: {error}"))
}

#[cfg(target_os = "linux")]
fn still_running(error: String) -> String {
    crate::i18n::tr(
        format!("The choice is saved, but the app has not stopped yet: {error}"),
        format!("选择已存储，但此 App 尚未停止：{error}"),
    )
}

/// Ask the owner for a permission. Only their answer turns it on.
fn request_permission(
    uid: u32,
    app: &crate::apps::App,
    perm: AppPermission,
    reason: Option<&str>,
) -> Result<Value, String> {
    let app_id = app.manifest.id.as_str();
    if perm.tier() == PermissionTier::SettingsOnly {
        return Err(format!("Only Settings turns on {}", perm.label().en()));
    }
    if app_policy::effective_coarse_state(uid, app_id, perm)?.is_enabled() {
        return Err("permission is already enabled".into());
    }
    let session = app_policy::coarse_prompt_session(uid, app_id, perm);
    let cap = perm.representative_cap();
    let id = match approvals::find_pending_exact(&session, &cap, Some(uid), None) {
        Some(request) => request.id,
        None => approvals::submit_owned(
            cap.verb,
            cap.scope,
            session,
            reason.map_or_else(|| perm.request_reason(app.manifest.name.current()), str::to_string),
            Some(format!("App permission request {app_id}")),
            Some(uid),
        )?,
    };
    Ok(json!({
        "id": id,
        "status": "pending",
        "enabled": false,
        "app_id": app_id,
        "permission": perm.as_str(),
        "permission_id": perm.as_str(),
    }))
}

/// For the command line and Apps, so its text is English in every language;
/// [`owner_settings`] is what a person sees.
///
/// This entry never turns anything on. It lists, shows, denies, revokes and
/// files a request; a permission or App call is enabled only by the owner's
/// answer to that request on the protected system prompt, or by an explicit
/// choice in the verified Settings window ([`owner_settings`]). That holds
/// for a caller with or without a management grant, for one permission and
/// for an App call alike.
pub async fn control(
    params: Value,
    client: &ClientIdentity,
    authority: Option<&Decision>,
) -> Result<Value, String> {
    let uid = client.require_uid()?;
    let action = super::permissions::required_string(&params, "action")?;
    if !matches!(
        action.as_str(),
        "list"
            | "overview"
            | "by_permission"
            | "show"
            | "show_choices"
            | "request"
            | "revoke"
            | "allow"
            | "deny"
            | "grant"
            | "enable"
            | "disable"
            | "set"
    ) {
        return Err("supported App permission actions: list, overview, by_permission, show, request, revoke, allow, deny; approval requires the privileged helper".into());
    }
    let has_app_call = params.get("app_call").and_then(Value::as_str).is_some();
    let is_coarse = coarse_permission_from_params(&params).is_some() || has_app_call;
    if !matches!(action.as_str(), "list" | "overview" | "by_permission") {
        let app = super::permissions::required_string(&params, "app_id")?;
        validate_app_id(&app)?;
    }
    if matches!(action.as_str(), "request" | "revoke") && !is_coarse {
        let key = super::permissions::required_string(&params, "permission_id")?;
        if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("permission_id must be a coarse permission name or the exact key returned by permissions_show".into());
        }
    }
    if action == "request" && !is_coarse {
        super::permissions::required_string(&params, "reason")?;
    }
    if widens_app_authority(&action, &params) {
        return Err("turning on an App permission or App call needs the owner's answer on the protected system prompt or in the system Settings window; use `request` to ask the owner".into());
    }
    // An ordinary owner process holds no management capability and is never
    // official. As on `permission.apps`, it proves instead that it is not an
    // App; what it may do here is already limited to looking, denying,
    // revoking and asking.
    match authority {
        Some(authority) => {
            if authority.owner_uid() != uid {
                return Err("App permission authority belongs to another owner".into());
            }
            if authority.is_owner_process() {
                super::app_sessions::require_non_app_caller(client).await?;
                authority.acknowledge_owner_process()?;
            } else {
                let _authorized =
                    authority.require(Cap::new(Verb::SYS_PERMISSIONS, Scope::name("manage")))?;
            }
        }
        None => super::app_sessions::require_non_app_caller(client).await?,
    }
    let home = client.require_home_dir()?;
    crate::paths::with_user_override(uid, home, async move {
        if matches!(action.as_str(), "list" | "overview" | "by_permission") {
            let root = std::path::PathBuf::from(std::env::var("YUOS_APPS_DIR")
                .unwrap_or_else(|_| "/usr/lib/yuos/apps".into()));
            let discovered = crate::apps::discover_all(&root);
            #[cfg(target_os = "linux")]
            let shell_id = yuos_display_registry::SHELL_APP;
            #[cfg(not(target_os = "linux"))]
            let shell_id = "desktop-shell";
            #[cfg(target_os = "linux")]
            let system_desktop = match system_desktop_present(&[
                std::path::Path::new("/usr/lib/yuos/system-desktop"),
            ]) {
                Ok(true) => Some(super::app_sessions::installed_system_desktop().map(|app| {
                    json!({"app_id": shell_id, "name": app.manifest.name,
                        "trust": app.trust_label(), "version": app.manifest.version})
                })),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            };
            #[cfg(not(target_os = "linux"))]
            let system_desktop: Option<Result<Value, String>> = None;
            let replace_shell = system_desktop.is_some();
            let mut apps = Vec::new();
            for id in discovered.verified.keys()
                .filter(|id| !replace_shell || id.as_str() != shell_id)
                .take(256)
            {
                let app = super::app_sessions::installed_app(id)?;
                let coarse_perms = coarse_app_permissions_view(uid, &app, Locale::En).unwrap_or_default();
                apps.push(json!({"app_id": id, "name": app.manifest.name,
                    "trust": app.trust_label(), "version": app.manifest.version,
                    "permissions": coarse_perms}));
            }
            let mut quarantined: Vec<_> = discovered.quarantined.iter()
                .filter(|(id, _)| !replace_shell || id.as_str() != shell_id)
                .take(256)
                .map(|(id, app)| json!({"app_id":id, "error":app.quarantine_reason()})).collect();
            let mut truncated = discovered.verified.keys()
                .filter(|id| !replace_shell || id.as_str() != shell_id).count() > 256
                || discovered.quarantined.keys()
                    .filter(|id| !replace_shell || id.as_str() != shell_id).count() > 256;
            if let Some(desktop) = system_desktop {
                include_system_desktop(&mut apps, &mut quarantined, &mut truncated, shell_id, desktop);
            }
            let by_permission = build_by_permission_catalog(uid, &discovered, Locale::En)?;
            return Ok(json!({
                "apps": apps,
                "permissions": by_permission,
                "quarantined": quarantined,
                "truncated": truncated,
            }));
        }
        let app_id = super::permissions::required_string(&params, "app_id")?;
        let (app, _package_lock) = permission_app(&app_id)?;
        app_policy::settle_publisher(
            uid,
            &crate::provenance::runtime::PackageRef::of(app.require_verified()?),
        )?;
        if matches!(action.as_str(), "show" | "show_choices") {
            let permissions = coarse_app_permissions_view(uid, &app, Locale::En)?;
            let app_calls = app_calls_view(uid, &app)?;
            return Ok(json!({
                "app_id": app_id,
                "trust": app.trust_label(),
                "permissions": permissions,
                "app_calls": app_calls,
                "pending": [],
                "recent": [],
            }));
        }
        if let Some(target) = params.get("app_call").and_then(Value::as_str) {
            let allowed = match action.as_str() {
                "allow" | "grant" | "enable" => true,
                "deny" | "revoke" | "disable" => false,
                "set" => params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .ok_or("set requires boolean `enabled`")?,
                _ => return Err("Invalid App call permission action.".into()),
            };
            app_policy::set_app_call_permission(uid, &app_id, target, allowed)?;
            let retired = super::authority::authority().revoke_app(uid, &app_id);
            #[cfg(target_os = "linux")]
            close_windows(uid, &app_id).await?;
            return Ok(json!({
                "app_id": app_id,
                "app_call": target,
                "enabled": allowed,
                "revoked": !allowed,
                "retired_grants": retired,
            }));
        }
        let perm = coarse_permission_from_params(&params)
            .ok_or("permission is not declared by the currently verified App; refresh permission details")?;
        if action == "request" {
            let reason = params.get("reason").and_then(Value::as_str);
            return request_permission(uid, &app, perm, reason);
        }
        let allowed = match action.as_str() {
            "allow" | "grant" | "enable" => true,
            "deny" | "revoke" | "disable" => false,
            "set" => params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or("set requires boolean `enabled`")?,
            _ => return Err("Invalid App permission action.".into()),
        };
        app_policy::set_coarse_permission(uid, &app_id, perm, allowed)?;
        let retired = super::authority::authority().revoke_app(uid, &app_id);
        #[cfg(target_os = "linux")]
        close_windows(uid, &app_id).await?;
        Ok(json!({
            "app_id": app_id,
            "permission": perm.as_str(),
            "permission_id": perm.as_str(),
            "enabled": allowed,
            "revoked": !allowed,
            "retired_grants": retired,
        }))
    }).await
}

#[cfg(target_os = "linux")]
fn system_desktop_present(paths: &[&std::path::Path]) -> Result<bool, String> {
    for path in paths {
        match std::fs::symlink_metadata(path) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot inspect system desktop: {error}")),
        }
    }
    Ok(false)
}

fn include_system_desktop(
    apps: &mut Vec<Value>,
    quarantined: &mut Vec<Value>,
    truncated: &mut bool,
    shell_id: &str,
    desktop: Result<Value, String>,
) {
    let (entries, value) = match desktop {
        Ok(app) => (apps, app),
        Err(error) => (quarantined, json!({"app_id": shell_id, "error": error})),
    };
    entries.insert(0, value);
    if entries.len() > 256 {
        entries.pop();
        *truncated = true;
    }
}

fn validate_app_id(app: &str) -> Result<(), String> {
    if app.len() > 128 || !app.starts_with(|c: char| c.is_ascii_lowercase())
        || !app.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
    {
        return Err("invalid installed App id".into());
    }
    Ok(())
}

pub(crate) fn validate_approval(request: &approvals::Request) -> Result<(), String> {
    approval_app(request).map(|_| ())
}

pub(crate) const NOT_DECLARED: LocalizedStr =
    LocalizedStr::new("permission is no longer declared by the verified App")
        .zh("已验证的 App 不再声明此权限");

pub(crate) fn approval_app(request: &approvals::Request) -> Result<crate::apps::App, String> {
    let (_, app_id) = app_policy::validate_request(request)?;
    let (app, _package_lock) = permission_app(&app_id)?;
    let cap = Cap::new(
        Verb::parse(&request.verb).ok_or("unknown permission verb")?,
        request.scope.clone(),
    );
    let declared = app
        .manifest
        .permissions
        .iter()
        .any(|perm| perm.representative_cap() == cap);
    if !declared {
        return Err(NOT_DECLARED.en().into());
    }
    if !app
        .require_verified()?
        .ceiling()
        .clamp(&crate::caps::CapSet::from_caps([cap]))
        .1
        .is_empty()
    {
        return Err("permission exceeds the current verified package ceiling".into());
    }
    Ok(app)
}

#[cfg(target_os = "linux")]
fn permission_app(app_id: &str) -> Result<(crate::apps::App, Option<()>), String> {
    if app_id == yuos_display_registry::SHELL_APP {
        let app = super::app_sessions::installed_system_desktop()?;
        Ok((app, None))
    } else {
        Ok((super::app_sessions::installed_app(app_id)?, None))
    }
}

#[cfg(not(target_os = "linux"))]
fn permission_app(app_id: &str) -> Result<(crate::apps::App, Option<()>), String> {
    Ok((super::app_sessions::installed_app(app_id)?, None))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_permissions.rs"
    ));
}
