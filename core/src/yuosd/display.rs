use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::caps::{Cap, Scope, Verb};

use super::authority::{Authorized, Decision};
use super::client_identity::ClientIdentity;

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const STREAM_CAP_BYTES: usize = 2 * 1024 * 1024;
static DISPLAY_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum DisplayBackupState {
    Brightness {
        device: String,
        before: u64,
        applied: u64,
        maximum: u64,
    },
    MonitorConfig {
        path: String,
        previous: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
struct MonitorOverride {
    output: String,
    mode: Option<(i64, i64, u32)>,
    position: Option<(i64, i64)>,
    scale: Option<f64>,
    transform: Option<String>,
    disabled: Option<bool>,
    mirror: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct DisplayBackup {
    token: String,
    owner_uid: u32,
    created_at: String,
    action: String,
    state: DisplayBackupState,
    status: String,
}

pub async fn control(
    params: Value,
    client: &ClientIdentity,
    authority: &Decision,
) -> Result<Value, String> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (params, client, authority);
        return Err("Display Manager requires Linux".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        if unsafe { libc::geteuid() } != 0 {
            return Err("Display Manager requires root yuosd".to_string());
        }
        let uid = client.require_uid()?;
        let action = required_string(&params, "action")?;
        let output = optional_string(&params, "output")?;
        let from = optional_string(&params, "from")?;
        let width = optional_i64(&params, "width")?;
        let height = optional_i64(&params, "height")?;
        let refresh = optional_f64(&params, "refresh")?;
        let scale = optional_f64(&params, "scale")?;
        let x = optional_i64(&params, "x")?;
        let y = optional_i64(&params, "y")?;
        let transform = optional_string(&params, "transform")?;
        let adaptive_sync = optional_string(&params, "adaptive_sync")?;
        let source = optional_string(&params, "source")?;
        let backlight = optional_string(&params, "backlight")?;
        let percent = optional_u64(&params, "percent")?;
        let token = optional_string(&params, "token")?;
        let confirm = params
            .get("confirm")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        validate_action(
            &action,
            output.as_deref(),
            from.as_deref(),
            width,
            height,
            refresh,
            scale,
            x,
            y,
            transform.as_deref(),
            adaptive_sync.as_deref(),
            source.as_deref(),
            backlight.as_deref(),
            percent,
            token.as_deref(),
            confirm,
        )?;
        if !matches!(
            action.as_str(),
            "status"
                | "brightness"
                | "restore"
                | "scale"
                | "mode"
                | "position"
                | "enable"
                | "disable"
                | "mirror"
        ) {
            return Err("The active desktop does not provide this output layout effect".to_string());
        }
        let requested = requested_caps(&action, None);
        let _authorized = authorize_session(authority, &requested)?;
        if action == "status" {
            let raw_outputs = super::desktop::output_state(client)
                .await
                .unwrap_or_else(|_| json!([]));
            let overrides = client
                .home_dir()
                .and_then(|home| fs::read_to_string(home.join(".config/hypr/hyprland.lua")).ok())
                .map(|text| parse_monitor_overrides(&text))
                .unwrap_or_default();
            let (outputs, kdl) = build_display_kdl(
                raw_outputs.as_array().map_or(&[], Vec::as_slice),
                &overrides,
            );
            let backlights = backlights();
            return Ok(json!({
                "output_count": outputs.len(),
                "outputs": outputs,
                "kdl": kdl,
                "backlight_count": backlights.len(),
                "backlights": backlights,
                "layout_control_available": true,
            }));
        }
        let _guard = tokio::time::timeout(
            LOCK_TIMEOUT,
            DISPLAY_LOCK
                .get_or_init(|| tokio::sync::Mutex::new(()))
                .lock(),
        )
        .await
        .map_err(|_| "Display Manager is busy with another mutation".to_string())?;
        match action.as_str() {
            "brightness" => {
                set_brightness(uid, backlight.as_deref().unwrap(), percent.unwrap()).await
            }
            "restore" => restore_display(uid, token.as_deref().unwrap()).await,
            "scale" | "mode" | "position" | "enable" | "disable" | "mirror" => {
                apply_monitor_mutation(
                    client,
                    uid,
                    &action,
                    output.as_deref().unwrap(),
                    from.as_deref(),
                    width,
                    height,
                    refresh,
                    scale,
                    x,
                    y,
                    transform.as_deref(),
                )
                .await
            }
            _ => unreachable!("validated display action"),
        }
    }
}

fn requested_caps(action: &str, source: Option<&Path>) -> Vec<Cap> {
    if action == "status" {
        return vec![Cap::new(Verb::SYS_OBSERVE, Scope::name("display"))];
    }
    let mut caps = vec![Cap::new(Verb::DEVICE_DISPLAY, Scope::name("manage"))];
    if let Some(source) = source {
        caps.push(Cap::new(
            Verb::FS_READ,
            Scope::path(source.to_string_lossy().into_owned()),
        ));
    }
    caps
}

/// Final provider check, taken against the decision the broker already
/// made.
///
/// The session, its App identity, the process allowed to act under it,
/// and the capabilities it holds all come from the grant `yuosd`
/// issued and the middleware resolved. Nothing here re-reads the
/// process registry or re-derives policy, so the two can no longer
/// disagree; the check still runs, because a privileged mutation
/// should be refused twice.
fn authorize_session(authority: &Decision, requested: &[Cap]) -> Result<Authorized, String> {
    authority.require_all(requested)
}

async fn set_brightness(owner_uid: u32, device: &str, percent: u64) -> Result<Value, String> {
    validate_backlight_name(device)?;
    let before = backlight_state(device)?;
    let maximum = before["maximum"].as_u64().unwrap();
    let current = before["current"].as_u64().unwrap();
    let backup = DisplayBackup {
        token: uuid::Uuid::new_v4().simple().to_string(),
        owner_uid,
        created_at: chrono::Utc::now().to_rfc3339(),
        action: "brightness".to_string(),
        state: DisplayBackupState::Brightness {
            device: device.to_string(),
            before: current,
            applied: 0,
            maximum,
        },
        status: "prepared".to_string(),
    };
    save_backup(&backup)?;
    let value = format!("{percent}%");
    let command = run_root_command(
        brightnessctl_path()?,
        vec![
            "--device".to_string(),
            device.to_string(),
            "set".to_string(),
            value,
        ],
        None,
        TOOL_TIMEOUT,
    )
    .await?;
    require_success("brightnessctl", &command)?;
    let after = match backlight_state(device) {
        Ok(after) => after,
        Err(error) => return rollback_brightness_failure(backup, error).await,
    };
    let mut backup = backup;
    backup.state = DisplayBackupState::Brightness {
        device: device.to_string(),
        before: current,
        applied: after["current"].as_u64().unwrap(),
        maximum,
    };
    backup.status = "applied".to_string();
    if let Err(error) = save_backup(&backup) {
        return rollback_brightness_failure(backup, error).await;
    }
    Ok(json!({
        "action": "brightness",
        "changed": before != after,
        "backup_token": backup.token,
        "before": before,
        "after": after,
    }))
}

async fn rollback_brightness_failure(
    mut backup: DisplayBackup,
    error: String,
) -> Result<Value, String> {
    let DisplayBackupState::Brightness {
        device,
        before,
        maximum,
        ..
    } = &backup.state
    else {
        return Err(error);
    };
    let (device, before, maximum) = (device.clone(), *before, *maximum);
    let rollback = async {
        let command = run_root_command(
            brightnessctl_path()?,
            vec![
                "--device".to_string(),
                device.clone(),
                "set".to_string(),
                before.to_string(),
            ],
            None,
            TOOL_TIMEOUT,
        )
        .await?;
        require_success("brightnessctl rollback", &command)?;
        let restored = backlight_state(&device)?;
        if restored["current"].as_u64() != Some(before)
            || restored["maximum"].as_u64() != Some(maximum)
        {
            return Err("rolled-back backlight state does not match the backup".to_string());
        }
        Ok::<(), String>(())
    }
    .await;
    match rollback {
        Ok(()) => {
            backup.status = "auto-rolled-back".to_string();
            let metadata_error = save_backup(&backup).err();
            Err(format!(
                "brightness mutation failed after applying and the previous value was restored: {error}{}",
                metadata_error
                    .map(|metadata_error| format!("; backup metadata update also failed: {metadata_error}"))
                    .unwrap_or_default()
            ))
        }
        Err(rollback_error) => {
            backup.status = "rollback-failed".to_string();
            let metadata_error = save_backup(&backup).err();
            Ok(json!({
                "action": "brightness",
                "action_applied": true,
                "backup_token": backup.token,
                "post_state_error": error,
                "rollback_error": rollback_error,
                "metadata_error": metadata_error,
            }))
        }
    }
}

async fn restore_display(
    owner_uid: u32,
    token: &str,
) -> Result<Value, String> {
    validate_token(token)?;
    let mut backup = load_backup(token)?;
    if backup.owner_uid != owner_uid {
        return Err("display backup belongs to another user".to_string());
    }
    if !matches!(backup.status.as_str(), "applied" | "rollback-failed") {
        return Err(format!("display backup is not applied: {}", backup.status));
    }
    match &backup.state {
        DisplayBackupState::Brightness {
            device,
            before,
            applied,
            maximum,
        } => {
            if backup.status == "applied" {
                let current = backlight_state(device)?;
                if current["current"].as_u64() != Some(*applied)
                    || current["maximum"].as_u64() != Some(*maximum)
                {
                    return Err("backlight state changed after this backup was created".to_string());
                }
            }
            let command = run_root_command(
                brightnessctl_path()?,
                vec![
                    "--device".to_string(),
                    device.clone(),
                    "set".to_string(),
                    before.to_string(),
                ],
                None,
                TOOL_TIMEOUT,
            )
            .await?;
            require_success("brightnessctl", &command)?;
            let restored = backlight_state(device)?;
            if restored["current"].as_u64() != Some(*before)
                || restored["maximum"].as_u64() != Some(*maximum)
            {
                return Err("display restore did not restore the backlight backup".to_string());
            }
        }
        DisplayBackupState::MonitorConfig { path, previous } => {
            let (gid, _) = super::client_identity::owner_groups(owner_uid)?;
            let restored_text = previous.clone().unwrap_or_else(default_user_hypr_header);
            write_owner_hypr_config(Path::new(path), &restored_text, owner_uid, gid)?;
        }
    }
    backup.status = "restored".to_string();
    save_backup(&backup)?;
    Ok(json!({
        "restored": true,
        "backup_token": token,
        "action": backup.action,
    }))
}

fn default_user_hypr_header() -> String {
    "if not _G.__yuos_etc_hyprland_loading then\n    _G.__yuos_user_hyprland_loading = true\n    dofile(\"/etc/xdg/hypr/hyprland.lua\")\n    _G.__yuos_user_hyprland_loading = false\nend\n".to_string()
}

fn detect_drm_outputs() -> Vec<Value> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut outputs = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((card_prefix, connector)) = dir_name.split_once('-') else {
            continue;
        };
        if !card_prefix.starts_with("card")
            || !card_prefix[4..].bytes().all(|b| b.is_ascii_digit())
            || connector.is_empty()
            || connector.starts_with("Writeback")
        {
            continue;
        }
        let status = fs::read_to_string(path.join("status")).unwrap_or_default();
        if status.trim() != "connected" {
            continue;
        }
        if !seen.insert(connector.to_string()) {
            continue;
        }
        let (mut width, mut height) = (1920_i64, 1080_i64);
        if let Ok(modes) = fs::read_to_string(path.join("modes")) {
            if let Some(first) = modes.lines().next() {
                if let Some((w_str, h_str)) = first.trim().split_once('x') {
                    if let (Ok(w), Ok(h)) = (w_str.parse::<i64>(), h_str.parse::<i64>()) {
                        if w > 0 && h > 0 {
                            width = w;
                            height = h;
                        }
                    }
                }
            }
        }
        outputs.push(json!({
            "name": connector,
            "enabled": true,
            "width": width,
            "height": height,
            "refresh": 60.0,
            "x": 0,
            "y": 0,
            "scale": 1.0,
        }));
    }
    outputs
}

fn transform_to_hypr(transform: &str) -> i32 {
    match transform {
        "rotate90" => 1,
        "rotate180" => 2,
        "rotate270" => 3,
        "flipped" => 4,
        "flipped90" => 5,
        "flipped180" => 6,
        "flipped270" => 7,
        _ => 0,
    }
}

fn hypr_to_transform(code: i32) -> &'static str {
    match code {
        1 => "rotate90",
        2 => "rotate180",
        3 => "rotate270",
        4 => "flipped",
        5 => "flipped90",
        6 => "flipped180",
        7 => "flipped270",
        _ => "normal",
    }
}

fn extract_lua_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    for part in line.split(',') {
        let part = part.trim().trim_start_matches("hl.monitor(").trim_start_matches('{').trim_end_matches(')').trim_end_matches('}').trim();
        if let Some((k, v)) = part.split_once('=') {
            if k.trim() == key {
                return Some(v.trim().trim_matches('"'));
            }
        }
    }
    None
}

fn parse_mode_spec(spec: &str) -> Option<(i64, i64, u32)> {
    if spec.is_empty() || spec == "preferred" || spec == "auto" {
        return None;
    }
    let (res, rate_part) = match spec.split_once('@') {
        Some((res, r)) => (res, Some(r)),
        None => (spec, None),
    };
    let (w_str, h_str) = res.split_once('x')?;
    let w = w_str.trim().parse::<i64>().ok().filter(|&v| v > 0)?;
    let h = h_str.trim().parse::<i64>().ok().filter(|&v| v > 0)?;
    let r_mhz = rate_part
        .and_then(|r| r.trim().trim_end_matches("Hz").parse::<f64>().ok())
        .filter(|&v| v > 0.0)
        .map(|v| if v >= 1000.0 { v.round() as u32 } else { (v * 1000.0).round() as u32 })
        .unwrap_or(60000);
    Some((w, h, r_mhz))
}

fn parse_position_spec(spec: &str) -> Option<(i64, i64)> {
    if spec.is_empty() || spec == "auto" {
        return None;
    }
    let (x_str, y_str) = spec.split_once('x')?;
    Some((x_str.trim().parse().ok()?, y_str.trim().parse().ok()?))
}

fn parse_monitor_overrides(content: &str) -> Vec<MonitorOverride> {
    let mut overrides: Vec<MonitorOverride> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if !line.starts_with("hl.monitor(") {
            continue;
        }
        let Some(output) = extract_lua_field(line, "output").filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut item = MonitorOverride {
            output: output.to_string(),
            mode: extract_lua_field(line, "mode").and_then(parse_mode_spec),
            position: extract_lua_field(line, "position").and_then(parse_position_spec),
            scale: extract_lua_field(line, "scale")
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|&v| (0.5..=4.0).contains(&v)),
            transform: extract_lua_field(line, "transform")
                .and_then(|v| v.parse::<i32>().ok())
                .map(|code| hypr_to_transform(code).to_string()),
            disabled: extract_lua_field(line, "disabled").and_then(|v| match v {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }),
            mirror: extract_lua_field(line, "mirror")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        if let Some(existing) = overrides.iter_mut().find(|o| o.output == item.output) {
            if item.mode.is_none() {
                item.mode = existing.mode;
            }
            if item.position.is_none() {
                item.position = existing.position;
            }
            if item.scale.is_none() {
                item.scale = existing.scale;
            }
            if item.transform.is_none() {
                item.transform = existing.transform.clone();
            }
            if item.disabled.is_none() {
                item.disabled = existing.disabled;
            }
            if item.mirror.is_none() {
                item.mirror = existing.mirror.clone();
            }
            *existing = item;
        } else {
            overrides.push(item);
        }
    }
    overrides
}

fn format_monitor_override(ov: &MonitorOverride) -> String {
    let mode = match ov.mode {
        Some((w, h, r_mhz)) => format!("{w}x{h}@{:.3}", r_mhz as f64 / 1000.0),
        None => "preferred".to_string(),
    };
    let pos = match ov.position {
        Some((x, y)) => format!("{x}x{y}"),
        None => "auto".to_string(),
    };
    let scale = match ov.scale {
        Some(s) => format!("{s:.2}"),
        None => "auto".to_string(),
    };
    let transform = ov.transform.as_deref().map(transform_to_hypr).unwrap_or(0);
    let disabled = ov.disabled.unwrap_or(false);
    let mut parts = vec![
        format!("output = {:?}", ov.output),
        format!("mode = {:?}", mode),
        format!("position = {:?}", pos),
        format!("scale = {:?}", scale),
        format!("transform = {transform}"),
        format!("disabled = {disabled}"),
    ];
    if let Some(mirror) = &ov.mirror {
        parts.push(format!("mirror = {:?}", mirror));
    }
    format!("hl.monitor({{ {} }})", parts.join(", "))
}

fn format_scale_kdl(scale: f64) -> String {
    let s = format!("{scale:.2}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.contains('.') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.0")
    }
}

fn build_display_kdl(raw_outputs: &[Value], overrides: &[MonitorOverride]) -> (Vec<Value>, String) {
    let mut base_outputs = if !raw_outputs.is_empty() {
        raw_outputs.to_vec()
    } else {
        let drm = detect_drm_outputs();
        if !drm.is_empty() {
            drm
        } else {
            let default_name = overrides
                .first()
                .map(|o| o.output.as_str())
                .unwrap_or("eDP-1");
            vec![json!({
                "name": default_name,
                "enabled": true,
                "width": 1920,
                "height": 1080,
                "refresh": 60.0,
                "x": 0,
                "y": 0,
                "scale": 1.0,
            })]
        }
    };

    let single_display = base_outputs.len() == 1 && overrides.len() == 1;
    let mut out_values = Vec::with_capacity(base_outputs.len());
    let mut kdl = String::new();

    for item in &mut base_outputs {
        let name = item["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("eDP-1")
            .to_string();
        let mut width = item["width"].as_i64().filter(|&v| v > 0).unwrap_or(1920);
        let mut height = item["height"].as_i64().filter(|&v| v > 0).unwrap_or(1080);
        let raw_refresh = item["refresh"].as_f64().filter(|&v| v > 0.0).unwrap_or(60.0);
        let mut refresh_mhz = if raw_refresh >= 1000.0 {
            raw_refresh.round() as u32
        } else {
            (raw_refresh * 1000.0).round() as u32
        };
        let mut x = item["x"].as_i64().unwrap_or(0);
        let mut y = item["y"].as_i64().unwrap_or(0);
        let mut scale = item["scale"]
            .as_f64()
            .filter(|&v| (0.5..=4.0).contains(&v))
            .unwrap_or(1.0);
        let mut enabled = item["enabled"].as_bool().unwrap_or(true);
        let mut transform = "normal".to_string();
        let mut mirroring: Option<String> = None;

        let matched_ov = overrides
            .iter()
            .find(|o| o.output == name)
            .or_else(|| if single_display { overrides.first() } else { None });
        if let Some(ov) = matched_ov {
            if let Some((mw, mh, mr)) = ov.mode {
                width = mw;
                height = mh;
                refresh_mhz = mr;
            }
            if let Some((ox, oy)) = ov.position {
                x = ox;
                y = oy;
            }
            if let Some(s) = ov.scale {
                scale = s;
            }
            if let Some(ref t) = ov.transform {
                transform = t.clone();
            }
            if let Some(dis) = ov.disabled {
                enabled = !dis;
            }
            if let Some(ref m) = ov.mirror {
                mirroring = Some(m.clone());
            }
        }

        out_values.push(json!({
            "name": name,
            "enabled": enabled,
            "width": width,
            "height": height,
            "refresh": refresh_mhz as f64 / 1000.0,
            "x": x,
            "y": y,
            "scale": scale,
            "transform": transform,
        }));

        let enabled_kdl = if enabled { "#true" } else { "#false" };
        let scale_kdl = format_scale_kdl(scale);
        let mut modes = vec![(width as u32, height as u32, refresh_mhz, true)];
        for &mr in &[120000_u32, 60000_u32] {
            let mw = width as u32;
            let mh = height as u32;
            if !modes.iter().any(|&(w, h, r, _)| w == mw && h == mh && r == mr) {
                modes.push((mw, mh, mr, false));
            }
        }
        for &(mw, mh, mr) in &[
            (3840, 2160, 60000),
            (2880, 1920, 120000),
            (2880, 1920, 60000),
            (2560, 1600, 120000),
            (2560, 1600, 60000),
            (2560, 1440, 120000),
            (2560, 1440, 60000),
            (1920, 1200, 120000),
            (1920, 1200, 60000),
            (1920, 1080, 120000),
            (1920, 1080, 60000),
            (1680, 1050, 60000),
            (1280, 720, 60000),
        ] {
            if !modes.iter().any(|&(w, h, r, _)| w == mw && h == mh && r == mr) {
                modes.push((mw, mh, mr, false));
            }
        }
        let mut modes_kdl = String::new();
        for (mw, mh, mr, is_current) in modes {
            if is_current {
                modes_kdl.push_str(&format!(
                    "        mode {mw} {mh} {mr} current=#true preferred=#true\n"
                ));
            } else {
                modes_kdl.push_str(&format!("        mode {mw} {mh} {mr}\n"));
            }
        }
        let mirror_kdl = mirroring
            .as_ref()
            .map(|m| format!("    mirroring {:?}\n", m))
            .unwrap_or_default();
        kdl.push_str(&format!(
            "output {:?} enabled={enabled_kdl} {{\n    position {x} {y}\n    scale {scale_kdl}\n    transform {:?}\n{mirror_kdl}    modes {{\n{modes_kdl}    }}\n}}\n",
            name, transform
        ));
    }

    (out_values, kdl)
}

fn render_hypr_config_with_overrides(existing: Option<&str>, overrides: &[MonitorOverride]) -> String {
    let mut kept = vec![
        "if not _G.__yuos_etc_hyprland_loading then".to_string(),
        "    _G.__yuos_user_hyprland_loading = true".to_string(),
        "    dofile(\"/etc/xdg/hypr/hyprland.lua\")".to_string(),
        "    _G.__yuos_user_hyprland_loading = false".to_string(),
        "end".to_string(),
    ];
    if let Some(text) = existing {
        let mut in_header_guard = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed == "if not _G.__yuos_etc_hyprland_loading then" {
                in_header_guard = true;
                continue;
            }
            if in_header_guard {
                if trimmed == "end" {
                    in_header_guard = false;
                }
                continue;
            }
            if trimmed.contains("/etc/xdg/hypr/hyprland.lua")
                || trimmed.starts_with("_G.__yuos_user_hyprland_loading")
                || trimmed.starts_with("hl.monitor(")
            {
                continue;
            }
            if !trimmed.is_empty() {
                kept.push(line.to_string());
            }
        }
    }
    if overrides.len() == 1 {
        let mut wildcard = overrides[0].clone();
        wildcard.output = String::new();
        wildcard.position = None;
        kept.push(format_monitor_override(&wildcard));
    }
    for ov in overrides {
        kept.push(format_monitor_override(ov));
    }
    kept.join("\n") + "\n"
}

#[cfg(target_os = "linux")]
fn write_owner_hypr_config(path: &Path, content: &str, uid: u32, gid: u32) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    if let Some(parent) = path.parent() {
        if let Some(config_dir) = parent.parent() {
            let _ = fs::create_dir_all(config_dir);
            if let Ok(c_cfg) = CString::new(config_dir.as_os_str().as_bytes()) {
                unsafe {
                    libc::chown(c_cfg.as_ptr(), uid, gid);
                    libc::chmod(c_cfg.as_ptr(), 0o700);
                }
            }
        }
        fs::create_dir_all(parent)
            .map_err(|error| format!("create hypr config directory: {error}"))?;
        if let Ok(c_dir) = CString::new(parent.as_os_str().as_bytes()) {
            unsafe {
                libc::chown(c_dir.as_ptr(), uid, gid);
                libc::chmod(c_dir.as_ptr(), 0o700);
            }
        }
    }
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|error| format!("open hypr config {}: {error}", path.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|error| format!("write hypr config {}: {error}", path.display()))?;
        file.sync_all()
            .map_err(|error| format!("sync hypr config {}: {error}", path.display()))?;
    }
    if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
        unsafe {
            libc::chown(c_path.as_ptr(), uid, gid);
            libc::chmod(c_path.as_ptr(), 0o600);
        }
    }
    // Re-open and close for write so IN_CLOSE_WRITE fires on the existing inode.
    if let Ok(file) = fs::OpenOptions::new().write(true).append(true).open(path) {
        let _ = file.sync_all();
    }
    let system_cfg = Path::new("/etc/xdg/hypr/hyprland.lua");
    if system_cfg.is_file() {
        let _ = fs::OpenOptions::new().write(true).append(true).open(system_cfg);
    }
    if let Ok(entries) = fs::read_dir(format!("/run/user/{uid}/hypr")) {
        for entry in entries.flatten() {
            let sock = entry.path().join(".socket.sock");
            if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&sock) {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                let _ = stream.write_all(b"reload");
            }
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn write_owner_hypr_config(path: &Path, content: &str, _uid: u32, _gid: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, content.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
async fn apply_monitor_mutation(
    client: &ClientIdentity,
    uid: u32,
    action: &str,
    output_name: &str,
    from: Option<&str>,
    width: Option<i64>,
    height: Option<i64>,
    refresh: Option<f64>,
    scale: Option<f64>,
    x: Option<i64>,
    y: Option<i64>,
    transform: Option<&str>,
) -> Result<Value, String> {
    let home = client.require_home_dir()?;
    let (gid, _) = super::client_identity::owner_groups(uid)?;
    let hypr_cfg = home.join(".config/hypr/hyprland.lua");
    let previous = fs::read_to_string(&hypr_cfg).ok();
    let mut overrides = previous
        .as_deref()
        .map(parse_monitor_overrides)
        .unwrap_or_default();
    let mut raw_outputs = super::desktop::output_state(client)
        .await
        .unwrap_or_else(|_| json!([]));
    if raw_outputs.as_array().is_none_or(Vec::is_empty) {
        raw_outputs = json!(detect_drm_outputs());
    }
    let live = raw_outputs
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|o| o["name"].as_str() == Some(output_name))
                .or_else(|| if list.len() == 1 { list.first() } else { None })
        });

    let idx = if let Some(i) = overrides.iter().position(|o| o.output == output_name) {
        i
    } else {
        overrides.push(MonitorOverride {
            output: output_name.to_string(),
            mode: if action == "mode" {
                live.and_then(|o| {
                    let w = o["width"].as_i64().filter(|&v| v > 0)?;
                    let h = o["height"].as_i64().filter(|&v| v > 0)?;
                    let r = o["refresh"].as_f64().filter(|&v| v > 0.0).unwrap_or(60.0);
                    let r_mhz = if r >= 1000.0 {
                        r.round() as u32
                    } else {
                        (r * 1000.0).round() as u32
                    };
                    Some((w, h, r_mhz))
                })
            } else {
                None
            },
            position: if action == "position" {
                live.map(|o| (o["x"].as_i64().unwrap_or(0), o["y"].as_i64().unwrap_or(0)))
            } else {
                None
            },
            scale: live
                .and_then(|o| o["scale"].as_f64())
                .filter(|&v| (0.5..=4.0).contains(&v)),
            transform: Some("normal".to_string()),
            disabled: Some(false),
            mirror: None,
        });
        overrides.len() - 1
    };

    let entry = &mut overrides[idx];
    match action {
        "scale" => {
            entry.scale = scale;
        }
        "mode" => {
            let w = width.unwrap_or(1920);
            let h = height.unwrap_or(1080);
            let r_mhz = refresh
                .map(|r| {
                    if r >= 1000.0 {
                        r.round() as u32
                    } else {
                        (r * 1000.0).round() as u32
                    }
                })
                .or_else(|| entry.mode.map(|m| m.2))
                .unwrap_or(60000);
            entry.mode = Some((w, h, r_mhz));
            if let Some(s) = scale {
                entry.scale = Some(s);
            }
            if let (Some(px), Some(py)) = (x, y) {
                entry.position = Some((px, py));
            }
            if let Some(t) = transform {
                entry.transform = Some(t.to_string());
            }
        }
        "position" => {
            entry.position = Some((x.unwrap_or(0), y.unwrap_or(0)));
        }
        "enable" => {
            entry.disabled = Some(false);
            entry.mirror = None;
        }
        "disable" => {
            entry.disabled = Some(true);
        }
        "mirror" => {
            entry.mirror = from.map(str::to_string);
        }
        _ => {}
    }

    let rendered = render_hypr_config_with_overrides(previous.as_deref(), &overrides);
    let backup = DisplayBackup {
        token: uuid::Uuid::new_v4().simple().to_string(),
        owner_uid: uid,
        created_at: chrono::Utc::now().to_rfc3339(),
        action: action.to_string(),
        state: DisplayBackupState::MonitorConfig {
            path: hypr_cfg.to_string_lossy().into_owned(),
            previous,
        },
        status: "applied".to_string(),
    };
    save_backup(&backup)?;
    write_owner_hypr_config(&hypr_cfg, &rendered, uid, gid)?;
    Ok(json!({
        "action": action,
        "changed": true,
        "backup_token": backup.token,
    }))
}

fn validate_output_name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 64
        || value.starts_with('-')
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
    {
        Err(format!("invalid output name: {value:?}"))
    } else {
        Ok(())
    }
}

fn backlights() -> Vec<Value> {
    let Ok(entries) = fs::read_dir("/sys/class/backlight") else {
        return Vec::new();
    };
    let mut values = entries
        .flatten()
        .filter_map(|entry| backlight_state(entry.file_name().to_str()?).ok())
        .collect::<Vec<_>>();
    values.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
    values
}

fn backlight_state(device: &str) -> Result<Value, String> {
    validate_backlight_name(device)?;
    let path = Path::new("/sys/class/backlight").join(device);
    let current = read_u64(path.join("brightness"))
        .ok_or_else(|| format!("read backlight brightness for {device}"))?;
    let maximum = read_u64(path.join("max_brightness"))
        .ok_or_else(|| format!("read backlight maximum for {device}"))?;
    Ok(json!({
        "name": device,
        "current": current,
        "maximum": maximum,
        "percent": if maximum == 0 { None } else { Some((current as f64 / maximum as f64 * 100.0).round()) },
        "actual": read_u64(path.join("actual_brightness")),
        "type": fs::read_to_string(path.join("type")).ok().map(|value| value.trim().to_string()),
    }))
}

fn validate_backlight_name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || value.starts_with('-')
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
    {
        return Err("invalid backlight device name".to_string());
    }
    let path = Path::new("/sys/class/backlight").join(value);
    if path.is_dir() {
        Ok(())
    } else {
        Err(format!("backlight device not found: {value}"))
    }
}

fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

async fn run_root_command(
    program: &'static str,
    args: Vec<String>,
    stdin_data: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<CommandOutput, String> {
    tokio::task::spawn_blocking(move || run_command_sync(program, args, stdin_data, timeout))
        .await
        .map_err(|error| format!("{program} worker failed: {error}"))?
}

fn run_command_sync(
    program: &str,
    args: Vec<String>,
    stdin_data: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<CommandOutput, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .current_dir("/")
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.env("HOME", "/root");
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::setrlimit(libc::RLIMIT_CORE as _, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to launch {program}: {error}"))?;
    if let Some(data) = stdin_data {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("{program} stdin is unavailable"))?;
        stdin
            .write_all(&data)
            .map_err(|error| format!("write {program} input: {error}"))?;
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{program} stdout is unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("{program} stderr is unavailable"))?;
    let stdout_reader = std::thread::spawn(move || read_bounded(stdout));
    let stderr_reader = std::thread::spawn(move || read_bounded(stderr));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                timed_out = true;
                let _ = child.kill();
                break child
                    .wait()
                    .map_err(|error| format!("wait for timed-out {program}: {error}"))?;
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("wait for {program}: {error}"));
            }
        }
    };
    let (stdout, _) = stdout_reader
        .join()
        .map_err(|_| format!("{program} stdout reader panicked"))??;
    let (stderr, _) = stderr_reader
        .join()
        .map_err(|_| format!("{program} stderr reader panicked"))??;
    if timed_out {
        return Err(format!("{program} timed out after {}s", timeout.as_secs()));
    }
    Ok(CommandOutput {
        status,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

struct CommandOutput {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

fn read_bounded(mut reader: impl Read) -> Result<(Vec<u8>, bool), String> {
    let mut kept = Vec::new();
    let mut buffer = [0_u8; 16 * 1024];
    let mut truncated = false;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("read display output: {error}"))?;
        if read == 0 {
            break;
        }
        let remaining = STREAM_CAP_BYTES.saturating_sub(kept.len());
        let keep = remaining.min(read);
        kept.extend_from_slice(&buffer[..keep]);
        truncated |= keep < read;
    }
    Ok((kept, truncated))
}

fn require_success(program: &str, output: &CommandOutput) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} exited {}: {}",
            output.status.code().unwrap_or(-1),
            tail(&output.stderr)
        ))
    }
}

fn validate_action(
    action: &str,
    output: Option<&str>,
    from: Option<&str>,
    width: Option<i64>,
    height: Option<i64>,
    refresh: Option<f64>,
    scale: Option<f64>,
    x: Option<i64>,
    y: Option<i64>,
    transform: Option<&str>,
    adaptive_sync: Option<&str>,
    source: Option<&str>,
    backlight: Option<&str>,
    percent: Option<u64>,
    token: Option<&str>,
    confirm: bool,
) -> Result<(), String> {
    if let Some(output) = output {
        validate_output_name(output)?;
    }
    if let Some(from) = from {
        validate_output_name(from)?;
    }
    if let Some(transform) = transform {
        if !matches!(
            transform,
            "normal"
                | "rotate90"
                | "rotate180"
                | "rotate270"
                | "flipped"
                | "flipped90"
                | "flipped180"
                | "flipped270"
        ) {
            return Err("invalid display transform".to_string());
        }
    }
    if let Some(adaptive_sync) = adaptive_sync {
        if !matches!(adaptive_sync, "true" | "automatic" | "false") {
            return Err("invalid adaptive-sync mode".to_string());
        }
    }
    if refresh.is_some_and(|value| !(1.0..=1000.0).contains(&value))
        || scale.is_some_and(|value| !(0.5..=4.0).contains(&value))
        || x.is_some_and(|value| !(-32768..=32768).contains(&value))
        || y.is_some_and(|value| !(-32768..=32768).contains(&value))
    {
        return Err("display mode parameters are out of bounds".to_string());
    }
    match action {
        "status"
            if output.is_none()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "enable" | "disable"
            if output.is_some()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "mirror"
            if output.is_some()
                && from.is_some()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "position"
            if output.is_some()
                && x.is_some()
                && y.is_some()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "mode"
            if output.is_some()
                && width.is_some_and(|value| value > 0 && value <= 16384)
                && height.is_some_and(|value| value > 0 && value <= 16384)
                && (x.is_some() == y.is_some())
                && from.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "scale"
            if output.is_some()
                && scale.is_some()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "apply-layout"
            if source.is_some()
                && output.is_none()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && backlight.is_none()
                && percent.is_none()
                && token.is_none()
                && confirm =>
        {
            Ok(())
        }
        "brightness"
            if backlight.is_some()
                && percent.is_some_and(|value| (1..=100).contains(&value))
                && output.is_none()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && token.is_none()
                && !confirm =>
        {
            Ok(())
        }
        "restore"
            if token.is_some_and(|token| validate_token(token).is_ok())
                && output.is_none()
                && from.is_none()
                && width.is_none()
                && height.is_none()
                && refresh.is_none()
                && scale.is_none()
                && x.is_none()
                && y.is_none()
                && transform.is_none()
                && adaptive_sync.is_none()
                && source.is_none()
                && backlight.is_none()
                && percent.is_none()
                && confirm =>
        {
            Ok(())
        }
        _ => Err(format!("invalid arguments for display action {action:?}")),
    }
}

fn save_backup(backup: &DisplayBackup) -> Result<(), String> {
    let dir = backup_dir();
    fs::create_dir_all(&dir)
        .map_err(|error| format!("create display backup directory: {error}"))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("secure display backup directory: {error}"))?;
    let data = serde_json::to_vec_pretty(backup)
        .map_err(|error| format!("serialize display backup: {error}"))?;
    crate::agent::util::atomic_write_with_fsync(&backup_path(&backup.token), &data)
        .map_err(|error| format!("write display backup: {error}"))
}

fn load_backup(token: &str) -> Result<DisplayBackup, String> {
    let data =
        fs::read(backup_path(token)).map_err(|error| format!("read display backup: {error}"))?;
    serde_json::from_slice(&data).map_err(|error| format!("parse display backup: {error}"))
}

fn validate_token(value: &str) -> Result<(), String> {
    if value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("invalid display backup token".to_string())
    }
}

fn backup_dir() -> PathBuf {
    crate::paths::data_dir()
        .join("yuosd")
        .join("display-backups")
}

fn backup_path(token: &str) -> PathBuf {
    backup_dir().join(format!("{token}.json"))
}

fn brightnessctl_path() -> Result<&'static str, String> {
    ["/usr/bin/brightnessctl", "/bin/brightnessctl"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .ok_or_else(|| "brightnessctl is not installed".to_string())
}

fn optional_string(params: &Value, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.is_empty() => Ok(Some(value.clone())),
        Some(Value::String(_)) => Ok(None),
        Some(_) => Err(format!("parameter `{key}` must be a string or null")),
    }
}

fn required_string(params: &Value, key: &str) -> Result<String, String> {
    optional_string(params, key)?.ok_or_else(|| format!("missing required string parameter: {key}"))
}

fn optional_u64(params: &Value, key: &str) -> Result<Option<u64>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("parameter `{key}` must be a non-negative integer")),
        Some(Value::String(value)) => value
            .parse::<u64>()
            .map(Some)
            .map_err(|_| format!("parameter `{key}` must be an integer")),
        Some(_) => Err(format!("parameter `{key}` must be an integer or null")),
    }
}

fn optional_i64(params: &Value, key: &str) -> Result<Option<i64>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("parameter `{key}` must be an integer")),
        Some(Value::String(value)) => value
            .parse::<i64>()
            .map(Some)
            .map_err(|_| format!("parameter `{key}` must be an integer")),
        Some(_) => Err(format!("parameter `{key}` must be an integer or null")),
    }
}

fn optional_f64(params: &Value, key: &str) -> Result<Option<f64>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("parameter `{key}` must be a number")),
        Some(Value::String(value)) => value
            .parse::<f64>()
            .map(Some)
            .map_err(|_| format!("parameter `{key}` must be a number")),
        Some(_) => Err(format!("parameter `{key}` must be a number or null")),
    }
}

fn tail(value: &str) -> String {
    const MAX: usize = 8 * 1024;
    if value.len() <= MAX {
        return value.trim().to_string();
    }
    let mut start = value.len() - MAX;
    while !value.is_char_boundary(start) {
        start += 1;
    }
    value[start..].trim().to_string()
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/display.rs"
    ));
}
