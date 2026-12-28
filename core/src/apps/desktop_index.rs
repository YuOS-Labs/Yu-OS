//! System-wide Desktop Application Index & Fast Native Launcher (`yu_open_app` / `yu open`).
//!
//! Scans built-in Yu OS Apps (`/usr/lib/yuos/apps`) and standard XDG / Flatpak
//! `.desktop` directories, caches the index in memory and `~/.cache/yuos/app-index.json`
//! keyed by directory `mtime`, and opens matched GUI apps through the user's
//! service manager.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::provenance::{envelope::ENVELOPE_FILE, trust_store, Envelope, TrustTier};

pub(crate) const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";
/// Gives each App its own scope and memory limit.
const APP_LAUNCHER: &str = "/usr/libexec/yuos-app-launch";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopAppEntry {
    pub app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yuos_app_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name_zh: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub generic_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    pub exec: String,
    pub binary: String,
    pub desktop_path: String,
    #[serde(default)]
    pub terminal: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedIndex {
    dir_mtimes: BTreeMap<String, u64>,
    entries: Vec<DesktopAppEntry>,
}

static MEMORY_INDEX: OnceLock<Mutex<Option<CachedIndex>>> = OnceLock::new();

fn current_user_home_and_uid() -> (PathBuf, u32) {
    let uid = crate::paths::current_owner_uid_override().unwrap_or_else(|| {
        #[cfg(unix)]
        {
            unsafe { libc::geteuid() as u32 }
        }
        #[cfg(not(unix))]
        {
            1000
        }
    });
    let home = crate::paths::current_home_override()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    (home, uid)
}

fn candidate_app_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let yuos_apps = Path::new("/usr/lib/yuos/apps");
    if let Ok(read) = fs::read_dir(yuos_apps) {
        for entry in read.flatten() {
            let app_dir = entry.path();
            let apps_subdir = app_dir.join("resources/usr/share/applications");
            if apps_subdir.is_dir() {
                dirs.push(apps_subdir);
            }
        }
    }
    for sys_dir in [
        "/usr/local/share/applications",
        "/usr/share/applications",
        "/var/lib/flatpak/exports/share/applications",
    ] {
        let p = PathBuf::from(sys_dir);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    for user_rel in [
        ".local/share/applications",
        ".local/share/flatpak/exports/share/applications",
    ] {
        let p = home.join(user_rel);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    dirs
}

fn compute_dir_mtimes(home: &Path) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    let yuos_apps = Path::new("/usr/lib/yuos/apps");
    if let Ok(meta) = fs::metadata(yuos_apps) {
        let secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        map.insert(yuos_apps.display().to_string(), secs);
    }
    for dir in candidate_app_dirs(home) {
        let secs = fs::metadata(&dir)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        map.insert(dir.display().to_string(), secs);
    }
    map
}

pub fn load_index() -> Vec<DesktopAppEntry> {
    let (home, _) = current_user_home_and_uid();
    let dir_mtimes = compute_dir_mtimes(&home);
    let cache_lock = MEMORY_INDEX.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache_lock.lock() {
        if let Some(cached) = guard.as_ref() {
            if cached.dir_mtimes == dir_mtimes {
                return cached.entries.clone();
            }
        }
    }

    let disk_cache_path = home.join(".cache/yuos/app-index.json");
    if let Ok(raw) = fs::read_to_string(&disk_cache_path) {
        if let Ok(cached) = serde_json::from_str::<CachedIndex>(&raw) {
            if cached.dir_mtimes == dir_mtimes {
                if let Ok(mut guard) = cache_lock.lock() {
                    *guard = Some(cached.clone());
                }
                return cached.entries;
            }
        }
    }

    let entries = build_index(&home);
    let cached = CachedIndex {
        dir_mtimes,
        entries: entries.clone(),
    };
    if let Some(parent) = disk_cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&cached) {
        let _ = fs::write(&disk_cache_path, serialized);
    }
    if let Ok(mut guard) = cache_lock.lock() {
        *guard = Some(cached);
    }
    entries
}

fn builtin_zh_aliases(app_id: &str, yuos_app_id: Option<&str>, name: &str) -> (String, Vec<String>) {
    let key = yuos_app_id.unwrap_or(app_id).to_ascii_lowercase();
    let lower_name = name.to_ascii_lowercase();
    if key.contains("term") || app_id == "com.yuos.Term" || lower_name == "terminal" {
        return (
            "终端".to_string(),
            vec![
                "终端".into(),
                "命令行".into(),
                "控制台".into(),
                "terminal".into(),
                "console".into(),
                "shell".into(),
                "term".into(),
            ],
        );
    }
    if key.contains("files") || app_id == "com.yuos.Files" || lower_name == "files" {
        return (
            "文件".to_string(),
            vec![
                "文件".into(),
                "文件管理器".into(),
                "文件夹".into(),
                "files".into(),
                "file manager".into(),
            ],
        );
    }
    if key.contains("settings") || app_id == "com.yuos.Settings" || lower_name == "settings" {
        return (
            "设置".to_string(),
            vec![
                "设置".into(),
                "系统设置".into(),
                "控制面板".into(),
                "settings".into(),
                "preferences".into(),
            ],
        );
    }
    if key.contains("browser")
        || key.contains("helium")
        || app_id == "com.yuos.Browser"
        || lower_name.contains("helium")
        || lower_name.contains("browser")
    {
        return (
            "浏览器".to_string(),
            vec![
                "浏览器".into(),
                "网页".into(),
                "上网".into(),
                "browser".into(),
                "helium".into(),
                "web".into(),
            ],
        );
    }
    if key.contains("store") || app_id == "com.yuos.Store" || lower_name.contains("store") {
        return (
            "应用商店".to_string(),
            vec![
                "应用商店".into(),
                "软件商店".into(),
                "商店".into(),
                "app store".into(),
                "store".into(),
            ],
        );
    }
    if key.contains("edit") || app_id == "com.yuos.Edit" {
        return (
            "文本编辑器".to_string(),
            vec![
                "文本编辑器".into(),
                "编辑器".into(),
                "记事本".into(),
                "笔记".into(),
                "text editor".into(),
                "editor".into(),
                "notes".into(),
            ],
        );
    }
    if key.contains("mail") || app_id == "com.yuos.Mail" {
        return (
            "邮件".to_string(),
            vec!["邮件".into(), "邮箱".into(), "mail".into(), "email".into()],
        );
    }
    if key.contains("calendar") || app_id == "com.yuos.Calendar" {
        return (
            "日历".to_string(),
            vec!["日历".into(), "日程".into(), "calendar".into()],
        );
    }
    if key.contains("player") || key.contains("media") || app_id == "com.yuos.Player" {
        return (
            "媒体播放器".to_string(),
            vec![
                "播放器".into(),
                "媒体播放器".into(),
                "视频".into(),
                "音乐".into(),
                "media player".into(),
                "player".into(),
            ],
        );
    }
    if key.contains("screenshot") || app_id == "com.yuos.Screenshot" {
        return (
            "截图".to_string(),
            vec!["截图".into(), "截屏".into(), "screenshot".into()],
        );
    }
    if key.contains("office") || app_id == "com.yuos.Office" {
        return (
            "办公".to_string(),
            vec!["办公".into(), "文档".into(), "office".into()],
        );
    }
    if key.contains("agent") || app_id == "com.yuos.Agent" {
        return (
            "Yu Agent".to_string(),
            vec!["助手".into(), "智能体".into(), "agent".into(), "yu agent".into()],
        );
    }
    (String::new(), Vec::new())
}

fn build_index(home: &Path) -> Vec<DesktopAppEntry> {
    let mut by_id: BTreeMap<String, DesktopAppEntry> = BTreeMap::new();

    if Path::new("/usr/local/bin/yuos-agent-ui").is_file() {
        let (zh, kw) = builtin_zh_aliases("com.yuos.Agent", Some("yuos-agent"), "Yu Agent");
        by_id.insert(
            "com.yuos.Agent".to_string(),
            DesktopAppEntry {
                app_id: "com.yuos.Agent".to_string(),
                yuos_app_id: Some("yuos-agent".to_string()),
                name: "Yu Agent".to_string(),
                name_zh: zh,
                generic_name: "AI Assistant".to_string(),
                comment: "Yu OS System Agent".to_string(),
                keywords: kw,
                exec: "/usr/local/bin/yuos-agent-ui".to_string(),
                binary: "yuos-agent-ui".to_string(),
                desktop_path: String::new(),
                terminal: false,
            },
        );
    }

    for dir in candidate_app_dirs(home) {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let yuos_app_id = dir
            .to_str()
            .and_then(|s| s.strip_prefix("/usr/lib/yuos/apps/"))
            .and_then(|rest| rest.split('/').next())
            .map(str::to_string);

        for item in read.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(entry) = parse_desktop_file(&path, yuos_app_id.as_deref()) {
                by_id.entry(entry.app_id.clone()).or_insert(entry);
            }
        }
    }

    // Also scan /usr/lib/yuos/apps/*/app.json for any GUI app without a .desktop file
    let yuos_apps = Path::new("/usr/lib/yuos/apps");
    if let Ok(read) = fs::read_dir(yuos_apps) {
        for item in read.flatten() {
            let app_dir = item.path();
            let Some(folder_id) = app_dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let manifest_path = app_dir.join("app.json");
            let Ok(raw) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if val.get("desktop").is_none() {
                continue;
            }
            let bin_path = app_dir.join("bin").join(folder_id);
            if !bin_path.is_file() {
                continue;
            }
            let already_indexed = by_id
                .values()
                .any(|e| e.yuos_app_id.as_deref() == Some(folder_id));
            if already_indexed {
                continue;
            }
            let name = val
                .get("name")
                .and_then(|n| {
                    n.as_str()
                        .or_else(|| n.get("en").and_then(Value::as_str))
                })
                .unwrap_or(folder_id)
                .to_string();
            let name_zh_manifest = val
                .get("name")
                .and_then(|n| n.get("zh").or_else(|| n.get("zh-CN")))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let (zh_alias, kw) = builtin_zh_aliases(folder_id, Some(folder_id), &name);
            let name_zh = if !name_zh_manifest.is_empty() {
                name_zh_manifest
            } else {
                zh_alias
            };
            let exec = if folder_id == "yuos-term" {
                bin_path.display().to_string()
            } else {
                format!("{} --gui", bin_path.display())
            };
            by_id.insert(
                folder_id.to_string(),
                DesktopAppEntry {
                    app_id: folder_id.to_string(),
                    yuos_app_id: Some(folder_id.to_string()),
                    name,
                    name_zh,
                    generic_name: String::new(),
                    comment: String::new(),
                    keywords: kw,
                    exec,
                    binary: folder_id.to_string(),
                    desktop_path: manifest_path.display().to_string(),
                    terminal: false,
                },
            );
        }
    }

    by_id.into_values().collect()
}

fn parse_desktop_file(path: &Path, yuos_app_id: Option<&str>) -> Option<DesktopAppEntry> {
    let raw = fs::read_to_string(path).ok()?;
    let app_id = path.file_stem()?.to_str()?.to_string();
    let mut in_desktop_entry = false;
    let mut entry_type = String::new();
    let mut hidden = false;
    let mut no_display = false;
    let mut name = String::new();
    let mut name_zh = String::new();
    let mut generic_name = String::new();
    let mut comment = String::new();
    let mut keywords = Vec::new();
    let mut exec = String::new();
    let mut terminal = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_desktop_entry = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Name" if name.is_empty() => name = val.to_string(),
            "Name[zh_CN]" | "Name[zh_TW]" | "Name[zh]" if name_zh.is_empty() => {
                name_zh = val.to_string()
            }
            "GenericName" if generic_name.is_empty() => generic_name = val.to_string(),
            "GenericName[zh_CN]" => generic_name = val.to_string(),
            "Comment" if comment.is_empty() => comment = val.to_string(),
            "Comment[zh_CN]" => comment = val.to_string(),
            "Keywords" | "Keywords[zh_CN]" => {
                for kw in val.split([';', ',']) {
                    let kw = kw.trim();
                    if !kw.is_empty() && !keywords.iter().any(|existing| existing == kw) {
                        keywords.push(kw.to_string());
                    }
                }
            }
            "Exec" if exec.is_empty() => exec = val.to_string(),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if hidden || (no_display && yuos_app_id.is_none()) {
        return None;
    }
    if !entry_type.is_empty() && entry_type != "Application" {
        return None;
    }
    if name.is_empty() || exec.is_empty() {
        return None;
    }

    // Override Exec for built-in Yu OS apps if `/usr/lib/yuos/apps/<id>/bin/<id>` exists
    if let Some(y_id) = yuos_app_id {
        let native_bin = Path::new("/usr/lib/yuos/apps").join(y_id).join("bin").join(y_id);
        if native_bin.is_file() {
            exec = if y_id == "yuos-term" {
                native_bin.display().to_string()
            } else {
                format!("{} --gui", native_bin.display())
            };
        }
    }

    let binary = extract_binary_name(&exec);
    let (zh_fallback, extra_kw) = builtin_zh_aliases(&app_id, yuos_app_id, &name);
    if name_zh.is_empty() && !zh_fallback.is_empty() {
        name_zh = zh_fallback;
    }
    for kw in extra_kw {
        if !keywords.iter().any(|e| e.eq_ignore_ascii_case(&kw)) {
            keywords.push(kw);
        }
    }

    Some(DesktopAppEntry {
        app_id,
        yuos_app_id: yuos_app_id.map(str::to_string),
        name,
        name_zh,
        generic_name,
        comment,
        keywords,
        exec,
        binary,
        desktop_path: path.display().to_string(),
        terminal,
    })
}

fn extract_binary_name(exec: &str) -> String {
    for token in exec.split_whitespace() {
        let token = token.trim_matches(|c| c == '"' || c == '\'');
        if token == "env" || token.contains('=') {
            continue;
        }
        return Path::new(token)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(token)
            .to_string();
    }
    String::new()
}

fn normalize_token(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .trim_end_matches(".desktop")
        .to_string()
}

fn score_entry(entry: &DesktopAppEntry, raw_query: &str) -> u32 {
    let q = normalize_token(raw_query);
    if q.is_empty() {
        return 0;
    }
    let app_id = normalize_token(&entry.app_id);
    let short_id = app_id
        .strip_prefix("com.yuos.")
        .or_else(|| app_id.strip_prefix("org.gnome."))
        .or_else(|| app_id.strip_prefix("org.kde."))
        .or_else(|| app_id.strip_prefix("org.mozilla."))
        .unwrap_or(&app_id);
    let yuos_id = entry
        .yuos_app_id
        .as_deref()
        .map(normalize_token)
        .unwrap_or_default();
    let yuos_short = yuos_id.strip_prefix("yuos-").unwrap_or(&yuos_id);
    let name = normalize_token(&entry.name);
    let name_zh = normalize_token(&entry.name_zh);
    let binary = normalize_token(&entry.binary);
    let generic = normalize_token(&entry.generic_name);

    if q == app_id
        || q == short_id
        || (!yuos_id.is_empty() && (q == yuos_id || q == yuos_short))
        || q == name
        || (!name_zh.is_empty() && q == name_zh)
        || q == binary
    {
        return if entry.yuos_app_id.is_some() { 100 } else { 98 };
    }

    if entry.keywords.iter().any(|kw| normalize_token(kw) == q) {
        return if entry.yuos_app_id.is_some() { 95 } else { 92 };
    }

    if name.starts_with(&q)
        || (!name_zh.is_empty() && name_zh.starts_with(&q))
        || short_id.starts_with(&q)
        || binary.starts_with(&q)
    {
        return if entry.yuos_app_id.is_some() { 88 } else { 84 };
    }

    if name.contains(&q)
        || (!name_zh.is_empty() && name_zh.contains(&q))
        || app_id.contains(&q)
        || binary.contains(&q)
        || generic.contains(&q)
        || entry.keywords.iter().any(|kw| normalize_token(kw).contains(&q))
    {
        return if entry.yuos_app_id.is_some() { 78 } else { 72 };
    }

    0
}

pub fn find_best_match<'a>(
    entries: &'a [DesktopAppEntry],
    query: &str,
) -> Option<&'a DesktopAppEntry> {
    entries
        .iter()
        .filter_map(|e| {
            let s = score_entry(e, query);
            (s > 0).then_some((s, e))
        })
        .max_by_key(|(s, _)| *s)
        .map(|(_, e)| e)
}

/// The App called exactly `query`, Yu OS Apps first. Settings pages are left
/// out: "打开蓝牙" asks to turn Bluetooth on, not to show its page.
pub fn find_by_name<'a>(
    entries: &'a [DesktopAppEntry],
    query: &str,
) -> Option<&'a DesktopAppEntry> {
    let query = normalize_token(query);
    entries
        .iter()
        .filter(|e| !e.app_id.starts_with("com.yuos.Settings."))
        .filter(|e| {
            [&e.name, &e.name_zh, &e.app_id]
                .iter()
                .any(|name| normalize_token(name) == query)
        })
        .max_by_key(|e| e.yuos_app_id.is_some())
}

/// Apps that Yu OS did not sign start in their sandbox, which the desktop sets up.
fn runs_in_sandbox(app_id: &str) -> bool {
    let dir = Path::new("/usr/lib/yuos/apps").join(app_id);
    let official = fs::read_to_string(dir.join(ENVELOPE_FILE))
        .ok()
        .and_then(|text| Envelope::parse(&text).ok())
        .is_some_and(|envelope| {
            trust_store()
                .key(&envelope.signature.key_id)
                .is_some_and(|key| key.tier == TrustTier::Vendor)
        });
    dir.is_dir() && !official
}

fn build_exec_argv(entry: &DesktopAppEntry, extra_args: &[String]) -> Vec<String> {
    let mut argv = Vec::new();
    for raw_token in entry.exec.split_whitespace() {
        let token = raw_token.trim_matches(|c| c == '"' || c == '\'');
        if token.starts_with('%') && token.len() == 2 {
            continue;
        }
        argv.push(token.to_string());
    }
    argv.extend(extra_args.iter().cloned());
    if entry.terminal && !argv.is_empty() {
        let term_bin = if Path::new("/usr/lib/yuos/apps/yuos-term/bin/yuos-term").is_file() {
            "/usr/lib/yuos/apps/yuos-term/bin/yuos-term"
        } else {
            "xterm"
        };
        let mut wrapped = vec![term_bin.to_string(), "-e".to_string()];
        wrapped.extend(argv);
        return wrapped;
    }
    argv
}

/// `systemd-run` arguments that open `argv` the way the Dock does.
///
/// The user's service manager starts the App, so it belongs to the desktop
/// session. An App that `yuosd` started itself would inherit the service's
/// sandbox and stop with it.
pub(crate) fn launch_args<'a>(
    argv: &[String],
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<String> {
    let mut args = [
        "--user",
        "--quiet",
        "--collect",
        "--service-type=exec",
        "--expand-environment=no",
        "--property=StandardOutput=null",
        // Long enough to report an App that cannot start.
        "--property=ExecStartPost=/usr/bin/sleep 0.2",
    ]
    .map(String::from)
    .to_vec();
    args.extend(
        env.into_iter()
            .map(|(name, value)| format!("--setenv={name}={value}")),
    );
    args.extend(["--", APP_LAUNCHER, "--"].map(String::from));
    args.extend_from_slice(argv);
    args
}

pub(crate) fn collect_owner_desktop_env(uid: u32, home: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let runtime_dir = format!("/run/user/{uid}");
    env.insert("XDG_RUNTIME_DIR".to_string(), runtime_dir.clone());
    env.insert(
        "DBUS_SESSION_BUS_ADDRESS".to_string(),
        format!("unix:path={runtime_dir}/bus"),
    );
    env.insert(
        "PULSE_SERVER".to_string(),
        format!("unix:{runtime_dir}/pulse/native"),
    );
    env.insert("XDG_SESSION_TYPE".to_string(), "wayland".to_string());
    env.insert(
        "XDG_CURRENT_DESKTOP".to_string(),
        "Hyprland:X-YuOS".to_string(),
    );
    env.insert("GDK_BACKEND".to_string(), "wayland,x11".to_string());
    env.insert("QT_QPA_PLATFORM".to_string(), "wayland;xcb".to_string());
    env.insert("GTK_IM_MODULE".to_string(), "fcitx".to_string());
    env.insert("QT_IM_MODULE".to_string(), "fcitx".to_string());
    env.insert("XMODIFIERS".to_string(), "@im=fcitx".to_string());
    env.insert("SDL_IM_MODULE".to_string(), "fcitx".to_string());
    env.insert("CRAFT_TITLEBAR".to_string(), "system".to_string());
    env.insert("PYTHONPATH".to_string(), "/usr/lib/yuos/python".to_string());
    env.insert("YUOS_APPS_DIR".to_string(), "/usr/lib/yuos/apps".to_string());
    env.insert("YUOS_PERMS_MODE".to_string(), "permissive".to_string());

    if let Ok(entries) = fs::read_dir("/tmp/.X11-unix") {
        let mut displays: Vec<u32> = entries
            .flatten()
            .filter_map(|item| {
                item.file_name()
                    .to_str()
                    .and_then(|s| s.strip_prefix('X'))
                    .and_then(|num| num.parse::<u32>().ok())
            })
            .collect();
        displays.sort_unstable();
        if let Some(num) = displays.first() {
            env.insert("DISPLAY".to_string(), format!(":{num}"));
        }
    }

    if let Ok(entries) = fs::read_dir(&runtime_dir) {
        for item in entries.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with("wayland-") && !name.ends_with(".lock") {
                env.insert("WAYLAND_DISPLAY".to_string(), name);
                break;
            }
        }
    }

    let mut best_live: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut best_any: Option<(std::time::SystemTime, PathBuf)> = None;
    for hypr_base in [format!("{runtime_dir}/hypr"), "/tmp/hypr".to_string()] {
        if let Ok(entries) = fs::read_dir(&hypr_base) {
            for item in entries.flatten() {
                let sock = item.path().join(".socket.sock");
                let Ok(meta) = fs::metadata(&sock) else {
                    continue;
                };
                let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                if best_any.as_ref().is_none_or(|(best, _)| mtime > *best) {
                    best_any = Some((mtime, item.path()));
                }
                #[cfg(unix)]
                if std::os::unix::net::UnixStream::connect(&sock).is_ok()
                    && best_live.as_ref().is_none_or(|(best, _)| mtime > *best)
                {
                    best_live = Some((mtime, item.path()));
                }
            }
        }
    }
    if let Some((_, instance)) = best_live.or(best_any) {
        // Another compositor may run beside the desktop. The lock names the desktop's own socket.
        if let Some(display) = fs::read_to_string(instance.join("hyprland.lock"))
            .ok()
            .and_then(|lock| lock.lines().nth(1).map(str::to_string))
        {
            env.insert("WAYLAND_DISPLAY".to_string(), display);
        }
        if let Some(sig) = instance.file_name() {
            env.insert(
                "HYPRLAND_INSTANCE_SIGNATURE".to_string(),
                sig.to_string_lossy().into_owned(),
            );
        }
    }

    let mut data_dirs = vec![
        "/usr/local/share".to_string(),
        "/usr/share".to_string(),
        format!("{}/.local/share/flatpak/exports/share", home.display()),
        "/var/lib/flatpak/exports/share".to_string(),
    ];
    if let Ok(entries) = fs::read_dir("/usr/lib/yuos/apps") {
        for item in entries.flatten() {
            let share = item.path().join("resources/usr/share");
            if share.is_dir() {
                data_dirs.push(share.display().to_string());
            }
        }
    }
    env.insert("XDG_DATA_DIRS".to_string(), data_dirs.join(":"));
    apply_desktop_session_env(&mut env);
    env
}

fn apply_desktop_session_env(env: &mut BTreeMap<String, String>) {
    let path = Path::new("/usr/share/yuos/desktop-session.env");
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "failed to read desktop session environment");
            return;
        }
    };

    for (line_number, line) in contents.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            tracing::warn!(
                path = %path.display(),
                line = line_number + 1,
                "ignoring malformed desktop session environment entry"
            );
            continue;
        };
        let key = key.trim();
        let valid_key = key
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        if !valid_key {
            tracing::warn!(
                path = %path.display(),
                line = line_number + 1,
                "ignoring invalid desktop session environment key"
            );
            continue;
        }

        env.insert(key.to_string(), value.trim().to_string());
    }
}

pub fn run(command: &str, args: &[String]) -> Result<Value, String> {
    let entries = load_index();
    match command {
        "list" => {
            let apps: Vec<Value> = entries
                .iter()
                .map(|e| {
                    json!({
                        "app_id": e.app_id,
                        "name": e.name,
                        "name_zh": e.name_zh,
                        "binary": e.binary,
                        "exec": e.exec,
                    })
                })
                .collect();
            Ok(json!({
                "count": apps.len(),
                "apps": apps,
            }))
        }
        "open" => {
            let Some(query) = args.first().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
                return Err("missing application name or ID to open".to_string());
            };
            let extra_args = &args[1..];
            let Some(entry) = find_best_match(&entries, query) else {
                return Err(format!(
                    "application `{query}` not found in desktop index; call with command=\"list\" to inspect installed applications"
                ));
            };
            let sandboxed = entry.yuos_app_id.as_deref().is_some_and(runs_in_sandbox);
            let argv = if sandboxed {
                ["/usr/local/bin/yu", "__desktop-menu", "run", entry.app_id.as_str()]
                    .map(String::from)
                    .into_iter()
                    .chain(extra_args.iter().cloned())
                    .collect()
            } else {
                build_exec_argv(entry, extra_args)
            };
            if argv.is_empty() {
                return Err(format!("application `{}` has an empty Exec command", entry.app_id));
            }
            let (home, uid) = current_user_home_and_uid();
            let mut env = collect_owner_desktop_env(uid, &home);

            let sock = hyprland_socket_path(&env);
            let window = sock
                .as_deref()
                .and_then(|sock| find_matching_window(sock, entry));
            let focus = || match (&sock, &window) {
                (Some(sock), Some(window)) => focus_hyprland_window(sock, window),
                _ => false,
            };
            // If no extra arguments were given, prefer focusing an existing
            // Hyprland window or waking a tray-minimized instance (e.g. WeChat)
            // instead of spawning a duplicate that silently exits.
            if extra_args.is_empty() {
                if focus() {
                    return Ok(json!({
                        "status": "focused",
                        "app_id": entry.app_id,
                        "name": entry.name,
                        "name_zh": entry.name_zh,
                    }));
                }
                if let Some(sock) = &sock {
                    if try_activate_tray_app(entry, uid, &env, sock).is_some() {
                        return Ok(json!({
                            "status": "activated",
                            "app_id": entry.app_id,
                            "name": entry.name,
                            "name_zh": entry.name_zh,
                        }));
                    }
                }
            }

            if let Some(y_id) = entry.yuos_app_id.as_ref().filter(|_| !sandboxed) {
                let data_dir = home.join(".local/share/yuos/apps").join(y_id);
                let _ = fs::create_dir_all(&data_dir);
                env.insert("YUOS_APP_ID".to_string(), y_id.clone());
                env.insert("YUOS_APP_GUI".to_string(), "1".to_string());
                env.insert("YUOS_SESSION".to_string(), format!("host-{y_id}"));
                env.insert("YUOS_DATA_DIR".to_string(), data_dir.display().to_string());
                let res_dir = Path::new("/usr/lib/yuos/apps")
                    .join(y_id)
                    .join("resources/usr");
                if res_dir.is_dir() {
                    env.insert(
                        "YUOS_APP_RESOURCE_DIR".to_string(),
                        res_dir.display().to_string(),
                    );
                }
            }

            let mut launch = vec![SYSTEMD_RUN.to_string()];
            launch.extend(launch_args(
                &argv,
                env.iter().map(|(name, value)| (name.as_str(), value.as_str())),
            ));
            let (launched, detail) = if crate::sandbox::has_host_exec_hook() {
                let value = crate::sandbox::exec_via_host_hook(
                    &launch,
                    &home.display().to_string(),
                    10,
                    false,
                )?;
                (
                    value["exit_code"] == 0,
                    value["stderr"].as_str().unwrap_or_default().to_string(),
                )
            } else {
                let output = std::process::Command::new(&launch[0])
                    .args(&launch[1..])
                    .envs(&env)
                    .output()
                    .map_err(|error| format!("failed to launch `{}`: {error}", argv[0]))?;
                (
                    output.status.success(),
                    String::from_utf8_lossy(&output.stderr).into_owned(),
                )
            };
            if !launched {
                return Err(format!("`{}` did not start. {detail}", argv[0]).trim_end().into());
            }
            // A running App shows a page or file in the window it has: none is still to come.
            Ok(json!({
                "status": if focus() { "opened" } else { "launched" },
                "app_id": entry.app_id,
                "name": entry.name,
                "name_zh": entry.name_zh,
                "command": argv,
            }))
        }
        other => Err(format!("unknown yu_open_app command `{other}` (expected `open` or `list`)")),
    }
}

fn hyprland_socket_path(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let sig = env.get("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime_dir = env.get("XDG_RUNTIME_DIR")?;
    let primary = PathBuf::from(runtime_dir).join("hypr").join(sig).join(".socket.sock");
    if primary.exists() {
        return Some(primary);
    }
    let fallback = PathBuf::from("/tmp/hypr").join(sig).join(".socket.sock");
    fallback.exists().then_some(fallback)
}

#[cfg(unix)]
fn hyprland_ipc(sock: &Path, command: &str) -> Option<String> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let mut stream = UnixStream::connect(sock).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(600)));
    stream.write_all(command.as_bytes()).ok()?;
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    Some(out)
}

#[cfg(not(unix))]
fn hyprland_ipc(_sock: &Path, _command: &str) -> Option<String> {
    None
}

fn window_match_tokens(entry: &DesktopAppEntry) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in [
        entry.app_id.as_str(),
        entry.yuos_app_id.as_deref().unwrap_or(""),
        entry.binary.as_str(),
        entry.name.as_str(),
        entry.name_zh.as_str(),
    ] {
        let low = raw.trim().to_ascii_lowercase();
        if !low.is_empty() && !tokens.contains(&low) {
            tokens.push(low.clone());
            if let Some(tail) = low.rsplit('.').next() {
                if tail.len() >= 3 && !tokens.contains(&tail.to_string()) {
                    tokens.push(tail.to_string());
                }
            }
        }
    }
    if tokens.iter().any(|t| t == "wechat" || t == "微信") {
        for alias in ["wechat", "weixin", "xwechat"] {
            if !tokens.iter().any(|t| t == alias) {
                tokens.push(alias.to_string());
            }
        }
    }
    tokens
}

fn find_matching_window(sock: &Path, entry: &DesktopAppEntry) -> Option<String> {
    let raw = hyprland_ipc(sock, "j/clients")?;
    let clients: Vec<Value> = serde_json::from_str(&raw).ok()?;
    let tokens = window_match_tokens(entry);
    for client in clients {
        let Some(addr) = client.get("address").and_then(Value::as_str) else {
            continue;
        };
        if !addr.starts_with("0x") || !addr[2..].chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let fields = [
            client.get("class").and_then(Value::as_str).unwrap_or(""),
            client.get("initialClass").and_then(Value::as_str).unwrap_or(""),
            client.get("title").and_then(Value::as_str).unwrap_or(""),
        ];
        let matched = fields.iter().any(|field| {
            let low = field.trim().to_ascii_lowercase();
            !low.is_empty() && tokens.contains(&low)
        });
        if matched {
            return Some(addr.to_string());
        }
    }
    None
}

fn focus_hyprland_window(sock: &Path, addr: &str) -> bool {
    if !addr.starts_with("0x") || !addr[2..].chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let cmd = format!(
        "eval local w = hl.get_window('address:{addr}'); \
         if w then \
           hl.dispatch(hl.dsp.window.alter_zorder({{ mode = 'top', window = w }})); \
           hl.dispatch(hl.dsp.focus({{ window = w }})); \
           return 'ok' \
         end"
    );
    hyprland_ipc(sock, &cmd).is_some()
}

/// Wake a running app minimized to the StatusNotifierItem system tray (e.g. WeChat).
#[cfg(target_os = "linux")]
fn try_activate_tray_app(
    entry: &DesktopAppEntry,
    uid: u32,
    env: &BTreeMap<String, String>,
    sock: &Path,
) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let bin_low = entry.binary.trim().to_ascii_lowercase();
    if bin_low.is_empty() {
        return None;
    }

    let mut matching_pids = Vec::new();
    if let Ok(proc_entries) = fs::read_dir("/proc") {
        for p in proc_entries.flatten() {
            let path = p.path();
            let Some(pid) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if fs::metadata(&path).ok().map(|m| m.uid()) != Some(uid) {
                continue;
            }
            let comm_match = fs::read_to_string(path.join("comm"))
                .ok()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case(&bin_low));
            let exe_match = !comm_match
                && fs::read_link(path.join("exe"))
                    .ok()
                    .and_then(|e| e.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
                    .is_some_and(|n| n == bin_low);
            if comm_match || exe_match {
                matching_pids.push(pid);
            }
        }
    }
    if matching_pids.is_empty() {
        return None;
    }

    let list_out = std::process::Command::new("busctl")
        .args(["--user", "list", "--no-legend", "--no-pager"])
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !list_out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&list_out.stdout);
    let mut activated = false;
    for line in stdout.lines() {
        let Some(name) = line.split_whitespace().next() else {
            continue;
        };
        let Some(rest) = name.strip_prefix("org.kde.StatusNotifierItem-") else {
            continue;
        };
        let Some(pid_str) = rest.split('-').next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if !matching_pids.contains(&pid) {
            continue;
        }
        let ok = std::process::Command::new("busctl")
            .args([
                "--user",
                "call",
                name,
                "/StatusNotifierItem",
                "org.kde.StatusNotifierItem",
                "Activate",
                "ii",
                "0",
                "0",
            ])
            .envs(env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            activated = true;
        }
    }
    if !activated {
        return None;
    }
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some(addr) = find_matching_window(sock, entry) {
            focus_hyprland_window(sock, &addr);
            return Some(addr);
        }
    }
    Some("tray".to_string())
}

#[cfg(not(target_os = "linux"))]
fn try_activate_tray_app(
    _entry: &DesktopAppEntry,
    _uid: u32,
    _env: &BTreeMap<String, String>,
    _sock: &Path,
) -> Option<String> {
    None
}
