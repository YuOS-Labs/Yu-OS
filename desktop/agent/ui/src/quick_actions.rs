//! Post-reply quick-jump action chips derived from an assistant message's
//! completed tool calls and reply references (reminders, email, calendar,
//! files, settings panes, apps, URLs, and in-app views).

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::icons;
use crate::session::ChatMessage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionTarget {
    Automations { job_id: Option<String> },
    Memory,
    Workspaces,
    Activities,
    Inbox,
    SettingsPane(String),
    YuApp { app_id: String },
    OpenApp(String),
    OpenPath(String),
    OpenUrl(String),
}

#[derive(Debug, Clone)]
pub(crate) struct QuickAction {
    pub(crate) icon: &'static [u8],
    pub(crate) label: String,
    pub(crate) target: ActionTarget,
}

const MAX_ACTIONS: usize = 4;

fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn pick<'a>(cjk: bool, zh: &'a str, en: &'a str) -> String {
    if cjk { zh.to_string() } else { en.to_string() }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    let needle = format!("--{name}");
    args.iter()
        .position(|a| a == &needle)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn str_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
}

fn push_unique(out: &mut Vec<QuickAction>, action: QuickAction) {
    if out.len() >= MAX_ACTIONS || out.iter().any(|existing| existing.target == action.target) {
        return;
    }
    out.push(action);
}

/// Extract deduplicated, high-signal quick-jump actions for a completed assistant message.
pub(crate) fn extract(message: &ChatMessage) -> Vec<QuickAction> {
    let mut out = Vec::new();
    let cjk = has_cjk(&message.content);

    for call in &message.tool_calls {
        let failed = !call.id.is_empty()
            && message
                .tool_results
                .iter()
                .any(|r| r.id == call.id && r.is_error);
        if failed {
            continue;
        }
        let (name, input) = unwrap_tool_call(&call.name, &call.input);
        if let Some(action) = action_for_tool(name, input, cjk) {
            push_unique(&mut out, action);
        }
    }

    if out.len() < MAX_ACTIONS {
        extract_text_links(&message.content, &mut out);
    }
    if out.len() < MAX_ACTIONS {
        extract_text_paths(&message.content, &mut out);
    }

    out
}

fn unwrap_tool_call<'a>(name: &'a str, input: &'a Value) -> (&'a str, &'a Value) {
    if name == "yu_tool_call" {
        if let Some(target) = input.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            let args = input.get("arguments").unwrap_or(&Value::Null);
            return (target, args);
        }
    }
    (name, input)
}

fn action_for_tool(name: &str, input: &Value, cjk: bool) -> Option<QuickAction> {
    if name == "yu_cron" {
        let cmd = input.get("command").and_then(Value::as_str).unwrap_or("");
        if matches!(cmd, "remove" | "disable") {
            return None;
        }
        let args: Vec<String> = input
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let job_id = args
            .first()
            .filter(|a| !a.starts_with('-'))
            .cloned();
        let title = flag_value(&args, "title");
        let is_once = args.iter().any(|a| a == "--once");
        let label = match title.as_deref() {
            Some(t) => truncate_label(t, 22),
            None => pick(cjk, "查看定时提醒", "Automations"),
        };
        let icon = if is_once || label.contains("提醒") || label.to_lowercase().contains("remind") {
            icons::BELL
        } else {
            icons::CLOCK
        };
        return Some(QuickAction {
            icon,
            label,
            target: ActionTarget::Automations { job_id },
        });
    }

    if name == "yu_open_app" {
        let cmd = input.get("command").and_then(Value::as_str).unwrap_or("open");
        if cmd != "open" {
            return None;
        }
        let query = str_field(input, &["query", "app", "name"])?;
        return Some(QuickAction {
            icon: icons::EXTERNAL_LINK,
            label: truncate_label(query, 20),
            target: ActionTarget::OpenApp(query.to_string()),
        });
    }

    if name == "yu_memory_notes" {
        let cmd = input.get("command").and_then(Value::as_str).unwrap_or("");
        if matches!(cmd, "set" | "add" | "write" | "update" | "save") {
            return Some(QuickAction {
                icon: icons::BRAIN,
                label: pick(cjk, "查看记忆", "Memory"),
                target: ActionTarget::Memory,
            });
        }
        return None;
    }

    // App MCP tools: `app_<app_id>__<tool>` (or bare `<app_id>.<tool>`).
    let app_id = name
        .strip_prefix("app_")
        .and_then(|rest| rest.split("__").next())
        .or_else(|| name.split('.').next().filter(|_| name.contains('.')));
    let Some(app_id) = app_id else {
        return None;
    };

    match app_id {
        "calendar" => {
            let label = str_field(input, &["title", "summary"])
                .map(|t| truncate_label(t, 22))
                .unwrap_or_else(|| pick(cjk, "打开日历", "Calendar"));
            Some(QuickAction {
                icon: icons::CLOCK,
                label,
                target: ActionTarget::YuApp {
                    app_id: "calendar".to_string(),
                },
            })
        }
        "email" | "yuos-mail" => {
            let label = str_field(input, &["subject"])
                .map(|t| truncate_label(t, 22))
                .unwrap_or_else(|| pick(cjk, "打开邮件", "Mail"));
            Some(QuickAction {
                icon: icons::MAIL_OPEN,
                label,
                target: ActionTarget::YuApp {
                    app_id: "yuos-mail".to_string(),
                },
            })
        }
        "yuos-files" | "fs" | "docs" | "doc" => {
            if let Some(p) = str_field(input, &["path", "dir", "directory", "file"]) {
                let path = Path::new(p);
                if path.exists() {
                    let base = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(p);
                    return Some(QuickAction {
                        icon: if path.is_dir() { icons::FOLDER } else { icons::FILE_TEXT },
                        label: truncate_label(base, 22),
                        target: ActionTarget::OpenPath(p.to_string()),
                    });
                }
            }
            Some(QuickAction {
                icon: icons::FOLDER,
                label: pick(cjk, "打开文件", "Files"),
                target: ActionTarget::YuApp {
                    app_id: "yuos-files".to_string(),
                },
            })
        }
        "yuos-edit" => {
            if let Some(p) = str_field(input, &["path", "file"])
                && Path::new(p).exists()
            {
                let base = Path::new(p).file_name().and_then(|n| n.to_str()).unwrap_or(p);
                return Some(QuickAction {
                    icon: icons::FILE_TEXT,
                    label: truncate_label(base, 22),
                    target: ActionTarget::OpenPath(p.to_string()),
                });
            }
            Some(QuickAction {
                icon: icons::FILE_TEXT,
                label: pick(cjk, "打开编辑器", "Editor"),
                target: ActionTarget::YuApp {
                    app_id: "yuos-edit".to_string(),
                },
            })
        }
        "audio-manager" => Some(QuickAction {
            icon: icons::SETTINGS_2,
            label: pick(cjk, "声音设置", "Sound"),
            target: ActionTarget::SettingsPane("sound".to_string()),
        }),
        "display-manager" => Some(QuickAction {
            icon: icons::MONITOR,
            label: pick(cjk, "显示设置", "Displays"),
            target: ActionTarget::SettingsPane("displays".to_string()),
        }),
        "bluetooth-manager" => Some(QuickAction {
            icon: icons::SETTINGS_2,
            label: pick(cjk, "蓝牙设置", "Bluetooth"),
            target: ActionTarget::SettingsPane("bluetooth".to_string()),
        }),
        "network-manager" => Some(QuickAction {
            icon: icons::WIFI,
            label: pick(cjk, "网络设置", "Network"),
            target: ActionTarget::SettingsPane("network".to_string()),
        }),
        "power-manager" => Some(QuickAction {
            icon: icons::SETTINGS_2,
            label: pick(cjk, "电源设置", "Power"),
            target: ActionTarget::SettingsPane("power".to_string()),
        }),
        "accessibility-manager" => Some(QuickAction {
            icon: icons::SETTINGS_2,
            label: pick(cjk, "辅助功能", "Accessibility"),
            target: ActionTarget::SettingsPane("accessibility".to_string()),
        }),
        "yuos-settings" => {
            let pane = str_field(input, &["pane", "page", "section"]).unwrap_or("");
            Some(QuickAction {
                icon: icons::SETTINGS,
                label: pick(cjk, "系统设置", "Settings"),
                target: ActionTarget::SettingsPane(pane.to_string()),
            })
        }
        "yuos-store" | "pkg" => Some(QuickAction {
            icon: icons::PACKAGE,
            label: pick(cjk, "应用商店", "App Store"),
            target: ActionTarget::YuApp {
                app_id: "yuos-store".to_string(),
            },
        }),
        "yuos-term" => Some(QuickAction {
            icon: icons::MONITOR,
            label: pick(cjk, "终端", "Terminal"),
            target: ActionTarget::YuApp {
                app_id: "yuos-term".to_string(),
            },
        }),
        "yuos-player" => Some(QuickAction {
            icon: icons::PLAY,
            label: pick(cjk, "播放器", "Player"),
            target: ActionTarget::YuApp {
                app_id: "yuos-player".to_string(),
            },
        }),
        "notify" | "yuos-notifications" => Some(QuickAction {
            icon: icons::BELL,
            label: pick(cjk, "通知收件箱", "Inbox"),
            target: ActionTarget::Inbox,
        }),
        "yuos-browser" | "search" | "web" | "browser-attached" => {
            if let Some(url) = str_field(input, &["url"])
                && (url.starts_with("https://") || url.starts_with("http://"))
            {
                return Some(QuickAction {
                    icon: icons::GLOBE,
                    label: url_host_label(url),
                    target: ActionTarget::OpenUrl(url.to_string()),
                });
            }
            None
        }
        other => {
            // Skip low-level headless utility apps; open any other installed GUI/web-UI app.
            if matches!(
                other,
                "exec" | "kv" | "db" | "log" | "net" | "netdiag" | "summarize" | "location-manager"
            ) {
                return None;
            }
            let app_dir = Path::new("/usr/lib/yuos/apps").join(other);
            if app_dir.join("web-ui.json").is_file() || app_dir.join("bin").is_dir() {
                let pretty = pretty_app_label(other);
                Some(QuickAction {
                    icon: icons::PACKAGE,
                    label: truncate_label(&pretty, 22),
                    target: ActionTarget::YuApp {
                        app_id: other.to_string(),
                    },
                })
            } else {
                None
            }
        }
    }
}

fn pretty_app_label(app_id: &str) -> String {
    let trimmed = app_id.strip_prefix("yuos-").unwrap_or(app_id);
    trimmed
        .split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn url_host_label(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let clean = host.strip_prefix("www.").unwrap_or(host);
    truncate_label(clean, 24)
}

fn extract_text_links(text: &str, out: &mut Vec<QuickAction>) {
    let mut added = 0usize;
    for raw in text.split_whitespace() {
        if added >= 2 || out.len() >= MAX_ACTIONS {
            break;
        }
        // Extract URL inside markdown `[text](url)` or bare `https://...`
        let candidate = if let Some(idx) = raw.find("https://").or_else(|| raw.find("http://")) {
            &raw[idx..]
        } else {
            continue;
        };
        let url = candidate.trim_end_matches(|c: char| {
            matches!(c, ')' | ']' | '>' | '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '`' | '。' | '，' | '）')
        });
        if url.len() < 12 || url.contains("wttr.in") || url.contains("ip-api.com") {
            continue;
        }
        let before = out.len();
        push_unique(
            out,
            QuickAction {
                icon: icons::GLOBE,
                label: url_host_label(url),
                target: ActionTarget::OpenUrl(url.to_string()),
            },
        );
        if out.len() > before {
            added += 1;
        }
    }
}

fn extract_text_paths(text: &str, out: &mut Vec<QuickAction>) {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return;
    }
    let mut added = 0usize;
    for raw in text.split_whitespace() {
        if added >= 2 || out.len() >= MAX_ACTIONS {
            break;
        }
        let cleaned = raw.trim_matches(|c: char| {
            matches!(c, '`' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | '.' | ';' | '：' | '，' | '。')
        });
        let candidate = if cleaned.starts_with(&home) {
            cleaned.to_string()
        } else if let Some(rest) = cleaned.strip_prefix("~/") {
            format!("{home}/{rest}")
        } else {
            continue;
        };
        let path = Path::new(&candidate);
        if !path.exists() || path == Path::new(&home) {
            continue;
        }
        let base = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&candidate);
        let before = out.len();
        push_unique(
            out,
            QuickAction {
                icon: if path.is_dir() { icons::FOLDER } else { icons::FILE_TEXT },
                label: truncate_label(base, 22),
                target: ActionTarget::OpenPath(candidate),
            },
        );
        if out.len() > before {
            added += 1;
        }
    }
}

/// Launch an external desktop target (app, settings pane, file/dir, or URL) detached.
pub(crate) fn launch_external(target: &ActionTarget) {
    match target {
        ActionTarget::SettingsPane(pane) => {
            let mut cmd = Command::new("yuos-settings");
            if !pane.is_empty() {
                cmd.arg(pane);
            }
            spawn_detached(&mut cmd);
        }
        ActionTarget::YuApp { app_id } => {
            let mut cmd = Command::new("/usr/local/bin/yu");
            cmd.args(["app", app_id, "--gui"]);
            spawn_detached(&mut cmd);
        }
        ActionTarget::OpenApp(query) => {
            let mut cmd = Command::new("/usr/local/bin/yu");
            cmd.args(["app", query, "--gui"]);
            if !spawn_in_app_slice(&mut cmd) {
                let mut fallback = Command::new("gtk-launch");
                fallback.arg(query);
                spawn_detached(&mut fallback);
            }
        }
        ActionTarget::OpenPath(path) => {
            if Path::new(path).is_dir() {
                let mut cmd = Command::new("yuos-files");
                cmd.arg(path);
                spawn_detached(&mut cmd);
            } else {
                let mut cmd = Command::new("xdg-open");
                cmd.arg(path);
                spawn_detached(&mut cmd);
            }
        }
        ActionTarget::OpenUrl(url) => {
            let mut cmd = Command::new("xdg-open");
            cmd.arg(url);
            spawn_detached(&mut cmd);
        }
        ActionTarget::Automations { .. }
        | ActionTarget::Memory
        | ActionTarget::Workspaces
        | ActionTarget::Activities
        | ActionTarget::Inbox => {}
    }
}

fn spawn_detached(cmd: &mut Command) {
    let _ = spawn_in_app_slice(cmd);
}

fn spawn_in_app_slice(cmd: &mut Command) -> bool {
    const APP_LAUNCH: &str = "/usr/libexec/yuos-app-launch";
    if Path::new(APP_LAUNCH).is_file() {
        let mut wrapped = Command::new(APP_LAUNCH);
        wrapped.arg("--").arg(cmd.get_program()).args(cmd.get_args());
        return wrapped
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}
