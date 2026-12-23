use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use super::request::{Entry, Namespace, MAX_ENTRIES, MAX_REQUEST, MAX_VALUE};
use super::{Authorized, BrokerError, PreferenceStore};
use crate::yuosd::client_identity::FsIdentityGuard;

pub(super) struct OwnerFiles {
    owner: u32,
    home: PathBuf,
}

impl OwnerFiles {
    pub(super) fn new(owner: u32, home: PathBuf) -> Self {
        Self { owner, home }
    }

    fn directory(&self, namespace: Namespace, create: bool) -> Result<Option<File>, BrokerError> {
        let mut components = if matches!(namespace, Namespace::BackgroundState) {
            vec![".local", "state"]
        } else {
            vec![".config"]
        };
        components.extend([
            "cosmic",
            namespace
                .config_id()
                .ok_or_else(|| unavailable("this resource has no writable configuration"))?,
            "v1",
        ]);
        self.owner_directory(&components, create)
    }

    fn owner_directory(
        &self,
        components: &[&str],
        create: bool,
    ) -> Result<Option<File>, BrokerError> {
        let mut directory =
            crate::yuosd::owner_files::directory(&self.home).map_err(unavailable)?;
        self.check_directory(&directory)?;
        for component in components {
            let component = std::ffi::CString::new(*component).map_err(unavailable)?;
            let mut fd = unsafe {
                libc::openat(
                    directory.as_raw_fd(),
                    component.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
                if !create {
                    return Ok(None);
                }
                if unsafe { libc::mkdirat(directory.as_raw_fd(), component.as_ptr(), 0o700) } != 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists
                {
                    return Err(unavailable(std::io::Error::last_os_error()));
                }
                fd = unsafe {
                    libc::openat(
                        directory.as_raw_fd(),
                        component.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
            }
            if fd < 0 {
                return Err(unavailable(std::io::Error::last_os_error()));
            }
            directory = unsafe { File::from_raw_fd(fd) };
            self.check_directory(&directory)?;
        }
        Ok(Some(directory))
    }

    fn check_directory(&self, directory: &File) -> Result<(), BrokerError> {
        let metadata = directory.metadata().map_err(unavailable)?;
        if !metadata.is_dir() || metadata.uid() != self.owner || metadata.mode() & 0o022 != 0 {
            return Err(BrokerError::authorization(
                "desktop preference directory is not exclusively owner-managed",
            ));
        }
        Ok(())
    }

    fn read_key(&self, directory: &File, key: &str) -> Result<Option<String>, BrokerError> {
        let key = std::ffi::CString::new(key).map_err(unavailable)?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                key.as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            let error = std::io::Error::last_os_error();
            return if error.kind() == std::io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(unavailable(error))
            };
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = file.metadata().map_err(unavailable)?;
        if !metadata.is_file()
            || metadata.uid() != self.owner
            || metadata.nlink() != 1
            || metadata.mode() & 0o022 != 0
            || metadata.len() > MAX_VALUE as u64
        {
            return Err(BrokerError::authorization(
                "desktop preference must be a bounded, single-link owner file",
            ));
        }
        let mut value = String::new();
        file.take(MAX_VALUE as u64 + 1)
            .read_to_string(&mut value)
            .map_err(unavailable)?;
        if value.len() > MAX_VALUE || value.contains('\0') {
            return Err(unavailable("desktop preference exceeds its value bound"));
        }
        Ok(Some(value))
    }

    fn write_key(&self, directory: &File, entry: &Entry) -> Result<(), BrokerError> {
        self.read_key(directory, &entry.key)?;
        let temporary = format!(".yuos-preference-{}", uuid::Uuid::new_v4().simple());
        let temporary_c = std::ffi::CString::new(temporary).map_err(unavailable)?;
        let key = std::ffi::CString::new(entry.key.as_str()).map_err(unavailable)?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                temporary_c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(unavailable(std::io::Error::last_os_error()));
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let prepared = file
            .write_all(entry.value.as_bytes())
            .and_then(|_| file.sync_all());
        if let Err(error) = prepared {
            unsafe {
                libc::unlinkat(directory.as_raw_fd(), temporary_c.as_ptr(), 0);
            }
            return Err(unavailable(error));
        }
        if unsafe {
            libc::renameat(
                directory.as_raw_fd(),
                temporary_c.as_ptr(),
                directory.as_raw_fd(),
                key.as_ptr(),
            )
        } != 0
        {
            let error = std::io::Error::last_os_error();
            unsafe {
                libc::unlinkat(directory.as_raw_fd(), temporary_c.as_ptr(), 0);
            }
            return Err(unavailable(error));
        }
        directory.sync_all().map_err(|_| {
            BrokerError::indeterminate(
                "desktop preference was replaced but directory durability is unconfirmed; refresh before retrying",
            )
        })?;
        let observed = self.read_key(directory, &entry.key).map_err(|_| BrokerError::indeterminate(
            "desktop preference was replaced but readback failed; refresh before retrying",
        ))?;
        if observed.as_deref() != Some(entry.value.as_str()) {
            return Err(BrokerError::indeterminate(
                "desktop preference changed after replacement; refresh before retrying",
            ));
        }
        Ok(())
    }
}

impl PreferenceStore for OwnerFiles {
    fn read(&self, namespace: Namespace, _proof: &Authorized) -> Result<Vec<Entry>, BrokerError> {
        let _identity = FsIdentityGuard::enter(self.owner).map_err(unavailable)?;
        if matches!(namespace, Namespace::KeyboardCatalog) {
            let mut entries = Vec::new();
            for (key, components) in [
                ("xdg", &[".config", "xkb", "rules"][..]),
                ("legacy", &[".xkb", "rules"][..]),
            ] {
                if let Some(directory) = self.owner_directory(components, false)? {
                    if let Some(value) = self.read_key(&directory, "evdev.xml")? {
                        entries.push(Entry {
                            key: key.into(),
                            value,
                        });
                    }
                }
            }
            return Ok(entries);
        }
        let Some(directory) = self.directory(namespace, false)? else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        let mut bytes = 0;
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", directory.as_raw_fd()))
            .map_err(unavailable)?
        {
            let entry = entry.map_err(unavailable)?;
            let Some(key) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !namespace.admits_key(&key) {
                continue;
            }
            let Some(value) = self.read_key(&directory, &key)? else {
                continue;
            };
            bytes += key.len() + value.len();
            if bytes > MAX_REQUEST / 2 || entries.len() == MAX_ENTRIES {
                return Err(unavailable("desktop preference snapshot exceeds its bound"));
            }
            entries.push(Entry { key, value });
        }
        entries.sort_by(|left, right| left.key.cmp(&right.key));
        Ok(entries)
    }

    fn write(
        &self,
        namespace: Namespace,
        entries: &[Entry],
        _proof: &Authorized,
    ) -> Result<(), BrokerError> {
        let _identity = FsIdentityGuard::enter(self.owner).map_err(unavailable)?;
        let directory = self
            .directory(namespace, true)?
            .ok_or_else(|| unavailable("desktop preference directory is unavailable"))?;
        for (index, entry) in entries.iter().enumerate() {
            if let Err(error) = self.write_key(&directory, entry) {
                return if index == 0 {
                    Err(error)
                } else {
                    Err(BrokerError::indeterminate(
                        "some desktop preferences were written before a later failure; refresh before retrying; no rollback was attempted",
                    ))
                };
            }
        }
        if matches!(namespace, Namespace::ThemeMode) && self.home.starts_with("/home/") {
            if let Some(entry) = entries.iter().find(|entry| entry.key == "is_dark") {
                let is_dark = entry.value.trim() == "true";
                self.sync_theme_mode(is_dark);
                self.sync_compositor_theme(is_dark);
            }
        }
        if matches!(namespace, Namespace::Panel | Namespace::Dock)
            && self.home.starts_with("/home/")
        {
            if let Some(entry) = entries.iter().find(|entry| entry.key == "anchor") {
                self.sync_panel_anchor(&entry.value);
            }
        }
        if matches!(namespace, Namespace::Background | Namespace::BackgroundState)
            && self.home.starts_with("/home/")
        {
            self.sync_background(entries);
        }
        if matches!(namespace, Namespace::Idle) && self.home.starts_with("/home/") {
            self.sync_idle_config(&directory);
        }
        if matches!(namespace, Namespace::Compositor) && self.home.starts_with("/home/") {
            self.sync_compositor_config(&directory);
        }
        Ok(())
    }
}

impl OwnerFiles {
    fn sync_compositor_config(&self, directory: &File) {
        let parse_number_after = |text: &str, marker: &str| -> Option<f64> {
            let idx = text.find(marker)?;
            let rest = text[idx + marker.len()..].trim_start();
            let rest = rest.strip_prefix("Some(").unwrap_or(rest).trim_start();
            let num_str: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
                .collect();
            num_str.parse::<f64>().ok()
        };
        let parse_bool_after = |text: &str, marker: &str| -> Option<bool> {
            let idx = text.find(marker)?;
            let rest = text[idx + marker.len()..].trim_start();
            let rest = rest.strip_prefix("Some(").unwrap_or(rest).trim_start();
            if rest.starts_with("true") {
                Some(true)
            } else if rest.starts_with("false") {
                Some(false)
            } else {
                None
            }
        };

        let focus_follows = self
            .read_key(directory, "focus_follows_cursor")
            .ok()
            .flatten()
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        let cursor_follows = self
            .read_key(directory, "cursor_follows_focus")
            .ok()
            .flatten()
            .map(|v| v.trim() == "true")
            .unwrap_or(false);
        let input_default = self
            .read_key(directory, "input_default")
            .ok()
            .flatten()
            .unwrap_or_default();
        let input_touchpad = self
            .read_key(directory, "input_touchpad")
            .ok()
            .flatten()
            .unwrap_or_default();

        let sensitivity = parse_number_after(&input_default, "speed:")
            .unwrap_or(0.0)
            .clamp(-1.0, 1.0);
        let accel_profile = if input_default.contains("Flat") {
            "flat"
        } else {
            "adaptive"
        };
        let left_handed = parse_bool_after(&input_default, "left_handed:").unwrap_or(false);
        let natural_scroll = parse_bool_after(&input_default, "natural_scroll:").unwrap_or(false);
        let scroll_factor = parse_number_after(&input_default, "scroll_factor:")
            .unwrap_or(1.0)
            .clamp(0.1, 10.0);
        let follow_mouse = if focus_follows { 1 } else { 2 };
        let no_warps = !cursor_follows;

        let tp_disable_while_typing =
            parse_bool_after(&input_touchpad, "disable_while_typing:").unwrap_or(true);
        let tp_natural_scroll =
            parse_bool_after(&input_touchpad, "natural_scroll:").unwrap_or(true);
        let tp_scroll_factor = parse_number_after(&input_touchpad, "scroll_factor:")
            .unwrap_or(1.0)
            .clamp(0.1, 10.0);
        let tp_clickfinger = !input_touchpad.contains("ButtonAreas");
        let tp_tap_to_click = parse_bool_after(&input_touchpad, "enabled:").unwrap_or(true);
        let tp_tap_button_map = if input_touchpad.contains("LeftMiddleRight") {
            "lmr"
        } else {
            "lrm"
        };
        let tp_tap_and_drag = parse_bool_after(&input_touchpad, "drag:").unwrap_or(true);
        let tp_drag_lock = if parse_bool_after(&input_touchpad, "drag_lock:").unwrap_or(false) {
            1
        } else {
            0
        };
        let touchpad_gestures = self
            .read_key(directory, "touchpad_gestures")
            .ok()
            .flatten()
            .unwrap_or_default();
        let tp_drag_3fg = if parse_bool_after(&touchpad_gestures, "drag_3fg:").unwrap_or(false) {
            1
        } else {
            0
        };

        let block = format!(
            "-- yuos-input-config-begin\n\
             hl.config({{\n\
             \x20   input = {{\n\
             \x20       sensitivity = {sensitivity:.2},\n\
             \x20       accel_profile = \"{accel_profile}\",\n\
             \x20       left_handed = {left_handed},\n\
             \x20       natural_scroll = {natural_scroll},\n\
             \x20       scroll_factor = {scroll_factor:.2},\n\
             \x20       follow_mouse = {follow_mouse},\n\
             \x20       touchpad = {{\n\
             \x20           disable_while_typing = {tp_disable_while_typing},\n\
             \x20           natural_scroll = {tp_natural_scroll},\n\
             \x20           scroll_factor = {tp_scroll_factor:.2},\n\
             \x20           clickfinger_behavior = {tp_clickfinger},\n\
             \x20           tap_to_click = {tp_tap_to_click},\n\
             \x20           tap_button_map = \"{tp_tap_button_map}\",\n\
             \x20           tap_and_drag = {tp_tap_and_drag},\n\
             \x20           drag_lock = {tp_drag_lock},\n\
             \x20           drag_3fg = {tp_drag_3fg},\n\
             \x20       }},\n\
             \x20   }},\n\
             \x20   cursor = {{\n\
             \x20       no_warps = {no_warps},\n\
             \x20   }},\n\
             }})\n\
             -- yuos-input-config-end"
        );

        let hypr_path = self.home.join(".config/hypr/hyprland.lua");
        let existing = std::fs::read_to_string(&hypr_path).ok();
        let mut kept = vec![
            "if not _G.__yuos_etc_hyprland_loading then".to_string(),
            "    _G.__yuos_user_hyprland_loading = true".to_string(),
            "    dofile(\"/etc/xdg/hypr/hyprland.lua\")".to_string(),
            "    _G.__yuos_user_hyprland_loading = false".to_string(),
            "end".to_string(),
        ];
        if let Some(text) = existing {
            let mut in_header = false;
            let mut in_input_block = false;
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed == "if not _G.__yuos_etc_hyprland_loading then" {
                    in_header = true;
                    continue;
                }
                if in_header {
                    if trimmed == "end" {
                        in_header = false;
                    }
                    continue;
                }
                if trimmed == "-- yuos-input-config-begin" {
                    in_input_block = true;
                    continue;
                }
                if in_input_block {
                    if trimmed == "-- yuos-input-config-end" {
                        in_input_block = false;
                    }
                    continue;
                }
                if trimmed.contains("/etc/xdg/hypr/hyprland.lua")
                    || trimmed.starts_with("_G.__yuos_user_hyprland_loading")
                {
                    continue;
                }
                if !trimmed.is_empty() {
                    kept.push(line.to_string());
                }
            }
        }
        kept.push(block);
        let content = kept.join("\n") + "\n";
        if let Some(parent) = hypr_path.parent() {
            let _ = std::fs::create_dir_all(parent);
            let _ = std::fs::write(&hypr_path, content);
        }
        self.reload_compositor();
    }

    fn sync_compositor_theme(&self, is_dark: bool) {
        const MARKER: &str = "-- yuos-titlebar-theme";
        let hypr_path = self.home.join(".config/hypr/hyprland.lua");
        let existing = std::fs::read_to_string(&hypr_path).unwrap_or_else(|_| {
            "if not _G.__yuos_etc_hyprland_loading then\n    _G.__yuos_user_hyprland_loading = true\n    dofile(\"/etc/xdg/hypr/hyprland.lua\")\n    _G.__yuos_user_hyprland_loading = false\nend\n".to_string()
        });
        let mut lines: Vec<String> = existing
            .lines()
            .filter(|line| !line.trim_end().ends_with(MARKER))
            .map(str::to_string)
            .collect();
        lines.push(format!(
            "hl.config({{ decoration = {{ titlebar_dark = {is_dark} }} }}) {MARKER}"
        ));
        if let Some(parent) = hypr_path.parent() {
            let _ = std::fs::create_dir_all(parent);
            let _ = std::fs::write(&hypr_path, lines.join("\n") + "\n");
        }
        self.reload_compositor();
    }

    fn reload_compositor(&self) {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::net::UnixStream;
            let hypr_dir = PathBuf::from(format!("/run/user/{}/hypr", self.owner));
            if let Ok(entries) = std::fs::read_dir(hypr_dir) {
                for entry in entries.flatten() {
                    let sock = entry.path().join(".socket.sock");
                    if let Ok(mut stream) = UnixStream::connect(sock) {
                        let _ = stream.write_all(b"reload");
                    }
                }
            }
        }
    }

    fn sync_background(&self, entries: &[Entry]) {
        let extract_path = |raw: &str| -> Option<String> {
            if let Some(idx) = raw.find("Path(\"") {
                let after = &raw[idx + 6..];
                if let Some(end) = after.find("\")") {
                    let candidate = after[..end].trim();
                    if candidate.starts_with('/') && !candidate.contains('\0') {
                        return Some(candidate.to_string());
                    }
                }
            }
            let trimmed = raw.trim().trim_matches('"');
            if trimmed.starts_with('/') && !trimmed.contains('\0') {
                Some(trimmed.to_string())
            } else {
                None
            }
        };

        let Some(selected_path) = entries
            .iter()
            .find(|e| e.key == "all" || e.key.starts_with("output."))
            .and_then(|e| extract_path(&e.value))
            .or_else(|| entries.iter().find_map(|e| extract_path(&e.value)))
        else {
            return;
        };

        let mut shell_visible_path = selected_path.clone();
        if selected_path.starts_with("/home/") {
            let src = std::path::Path::new(&selected_path);
            if let Some(fname) = src.file_name().and_then(|n| n.to_str()) {
                let dest_rel = format!(
                    ".local/share/yuos/apps/desktop-shell/desktop-shell/.local/state/caelestia/wallpaper/{fname}"
                );
                let dest = self.home.join(&dest_rel);
                if let Some(parent) = dest.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if std::fs::copy(src, &dest).is_ok() {
                    shell_visible_path = format!("/home/yuos/.local/state/caelestia/wallpaper/{fname}");
                }
            }
        }

        for (rel, content) in [
            (
                ".local/share/yuos/apps/desktop-shell/desktop-shell/.local/state/caelestia/wallpaper/path.txt",
                &shell_visible_path,
            ),
            (
                ".local/share/yuos/apps/desktop-shell/.local/state/caelestia/wallpaper/path.txt",
                &selected_path,
            ),
            (
                ".local/state/caelestia/wallpaper/path.txt",
                &selected_path,
            ),
        ] {
            let path = self.home.join(rel);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
                let _ = std::fs::write(&path, format!("{content}\n"));
            }
        }
    }

    fn sync_panel_anchor(&self, raw_anchor: &str) {
        let lower = raw_anchor.trim().trim_matches('"').to_ascii_lowercase();
        let pos = match lower.as_str() {
            "bottom" => "bottom",
            "left" => "left",
            "right" => "right",
            _ => "top",
        };
        for rel in [
            ".local/share/yuos/apps/desktop-shell/desktop-shell/quiet-desktop.json",
            ".local/share/yuos/apps/desktop-shell/quiet-desktop.json",
        ] {
            let path = self.home.join(rel);
            let mut obj = std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|val| val.as_object().cloned())
                .unwrap_or_default();
            obj.insert("barPosition".into(), serde_json::Value::String(pos.into()));
            obj.entry("pins").or_insert_with(|| {
                serde_json::json!([
                    "com.yuos.Files",
                    "com.yuos.Browser",
                    "com.yuos.Term",
                    "com.yuos.Store",
                    "com.yuos.Launcher"
                ])
            });
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
                if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
                    let _ = std::fs::write(&path, format!("{serialized}\n"));
                }
            }
        }
    }

    fn sync_idle_config(&self, directory: &File) {
        let parse_ron_ms = |raw: Option<String>| -> Option<Option<u64>> {
            let trimmed = raw?.trim().to_string();
            if trimmed == "None" {
                return Some(None);
            }
            let inner = trimmed
                .strip_prefix("Some(")
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(&trimmed)
                .trim();
            inner.parse::<u64>().ok().map(Some)
        };
        let screen_off = parse_ron_ms(self.read_key(directory, "screen_off_time").ok().flatten())
            .unwrap_or(Some(900_000));
        let suspend_ac = parse_ron_ms(self.read_key(directory, "suspend_on_ac_time").ok().flatten())
            .unwrap_or(None);
        let suspend_bat = parse_ron_ms(
            self.read_key(directory, "suspend_on_battery_time")
                .ok()
                .flatten(),
        )
        .unwrap_or(Some(1_800_000));
        let lock_delay = parse_ron_ms(self.read_key(directory, "lock_delay").ok().flatten())
            .unwrap_or(Some(0));

        let seconds = |ms: Option<u64>| match ms {
            Some(ms) if ms > 0 => (true, (ms / 1000).max(60)),
            _ => (false, 86_400),
        };
        let (screen_enabled, screen_sec) = seconds(screen_off);
        let (ac_enabled, ac_sec) = seconds(suspend_ac);
        let (bat_enabled, bat_sec) = seconds(suspend_bat);
        let lock_enabled = screen_enabled && lock_delay.is_some();
        let lock_sec = screen_sec + lock_delay.unwrap_or(0) / 1000;

        let timeouts = serde_json::json!([
            {
                "enabled": lock_enabled,
                "timeout": lock_sec,
                "idleAction": "lock"
            },
            {
                "enabled": screen_enabled,
                "timeout": screen_sec,
                "idleAction": "dpms off",
                "returnAction": "dpms on"
            },
            {
                "enabled": ac_enabled,
                "timeout": ac_sec,
                "idleAction": "suspend-ac"
            },
            {
                "enabled": bat_enabled,
                "timeout": bat_sec,
                "idleAction": "suspend-battery"
            }
        ]);

        for rel in [
            ".local/share/yuos/apps/desktop-shell/desktop-shell/.config/caelestia/shell.json",
            ".local/share/yuos/apps/desktop-shell/.config/caelestia/shell.json",
            ".config/caelestia/shell.json",
        ] {
            let path = self.home.join(rel);
            let mut root = std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|val| val.as_object().cloned())
                .unwrap_or_default();
            let general = root
                .entry("general")
                .or_insert_with(|| serde_json::json!({}));
            if !general.is_object() {
                *general = serde_json::json!({});
            }
            if let Some(general_obj) = general.as_object_mut() {
                let idle = general_obj
                    .entry("idle")
                    .or_insert_with(|| serde_json::json!({}));
                if !idle.is_object() {
                    *idle = serde_json::json!({});
                }
                if let Some(idle_obj) = idle.as_object_mut() {
                    idle_obj.insert("timeouts".into(), timeouts.clone());
                }
            }
            let utilities = root
                .entry("utilities")
                .or_insert_with(|| serde_json::json!({}));
            if !utilities.is_object() {
                *utilities = serde_json::json!({});
            }
            if let Some(utilities_obj) = utilities.as_object_mut() {
                let toasts = utilities_obj
                    .entry("toasts")
                    .or_insert_with(|| serde_json::json!({}));
                if !toasts.is_object() {
                    *toasts = serde_json::json!({});
                }
                if let Some(toasts_obj) = toasts.as_object_mut() {
                    toasts_obj.insert("configLoaded".into(), serde_json::Value::Bool(false));
                }
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
                if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(root)) {
                    let _ = std::fs::write(&path, format!("{serialized}\n"));
                }
            }
        }
    }

    fn sync_theme_mode(&self, is_dark: bool) {
        let appearance = if is_dark { "dark" } else { "light" };
        let preset = if is_dark { "obsidian" } else { "daylight" };
        let is_dark_text = if is_dark { "true\n" } else { "false\n" };
        for rel in [
            ".local/share/yuos/apps/desktop-shell/desktop-shell/quiet-desktop.json",
            ".local/share/yuos/apps/desktop-shell/quiet-desktop.json",
        ] {
            let path = self.home.join(rel);
            let mut obj = std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|val| val.as_object().cloned())
                .unwrap_or_default();
            obj.insert("appearance".into(), serde_json::Value::String(appearance.into()));
            obj.insert("themePreset".into(), serde_json::Value::String(preset.into()));
            obj.entry("pins").or_insert_with(|| {
                serde_json::json!([
                    "com.yuos.Files",
                    "com.yuos.Browser",
                    "com.yuos.Term",
                    "com.yuos.Store",
                    "com.yuos.Launcher"
                ])
            });
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
                if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
                    let _ = std::fs::write(&path, format!("{serialized}\n"));
                }
            }
        }
        if let Ok(apps_dir) = std::fs::read_dir(self.home.join(".local/share/yuos/apps")) {
            for entry in apps_dir.flatten() {
                if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                    let target = entry
                        .path()
                        .join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                        let _ = std::fs::write(&target, is_dark_text);
                    }
                }
            }
        }
        for gtk in ["gtk-3.0", "gtk-4.0"] {
            let settings = self.home.join(".config").join(gtk).join("settings.ini");
            if let Some(parent) = settings.parent() {
                let _ = std::fs::create_dir_all(parent);
                let _ = std::fs::write(
                    &settings,
                    format!(
                        "[Settings]\ngtk-application-prefer-dark-theme={}\ngtk-icon-theme-name=Cosmic\ngtk-decoration-layout=appmenu:minimize,maximize,close\n",
                        u8::from(is_dark)
                    ),
                );
            }
        }
    }
}

fn unavailable(error: impl std::fmt::Display) -> BrokerError {
    BrokerError::unavailable(format!("owner desktop preferences unavailable: {error}"))
}
