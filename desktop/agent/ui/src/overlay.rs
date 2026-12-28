use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::PathBuf;

use cosmic::app::Task;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::{
    IcedMargin, IcedOutput, SctkLayerSurfaceSettings,
};
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    Anchor, KeyboardInteractivity, Layer, destroy_layer_surface, get_layer_surface,
};
use cosmic::iced::{Limits, Point, Size, Subscription};
use cosmic::iced::window::{self, Id as SurfaceId};
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use tokio::io::AsyncReadExt;
use tokio::net::UnixListener;

use crate::Message;
use crate::live_stage::{self, LiveStage};
pub(crate) use yuos_sdk::ask_yu::Activation as OverlayActivation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayCommand {
    VoiceStart,
    VoiceStartTemporary,
    VoiceStop,
    LiveVoiceToggle,
    DictationToggle,
    /// The Settings window changed the voice wake configuration.
    WakeReload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    OpenSession(Option<String>),
    OpenAutomations(Option<String>),
    OpenView(String),
    ShareToWorkspace(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub(crate) const DEFAULT_HUD_WIDTH: f32 = 324.0;
pub(crate) const MIN_HUD_WIDTH: f32 = 240.0;
pub(crate) const MAX_HUD_WIDTH: f32 = 1200.0;
pub(crate) const DEFAULT_HUD_HEIGHT: f32 = 370.0;
pub(crate) const MIN_HUD_HEIGHT: f32 = 160.0;
pub(crate) const DEFAULT_HUD_FONT_SIZE: f32 = 12.5;
pub(crate) const MIN_HUD_FONT_SIZE: f32 = 9.5;
pub(crate) const MAX_HUD_FONT_SIZE: f32 = 22.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResizeCorner {
    BottomRight,
    TopRight,
    BottomLeft,
    TopLeft,
}

impl ResizeCorner {
    pub(crate) fn grow_left(self) -> bool {
        matches!(self, Self::BottomLeft | Self::TopLeft)
    }

    pub(crate) fn grow_up(self) -> bool {
        matches!(self, Self::TopRight | Self::TopLeft)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VoiceHudSize {
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Default for VoiceHudSize {
    fn default() -> Self {
        Self {
            width: DEFAULT_HUD_WIDTH,
            height: DEFAULT_HUD_HEIGHT,
        }
    }
}

impl VoiceHudSize {
    pub(crate) fn clamped(width: f32, height: f32) -> Self {
        Self {
            width: width.clamp(MIN_HUD_WIDTH, MAX_HUD_WIDTH).round(),
            height: height.max(MIN_HUD_HEIGHT).round(),
        }
    }
}

pub(crate) fn load_voice_hud_font_size() -> f32 {
    let Some(path) = agent_ui_prefs_path() else {
        return DEFAULT_HUD_FONT_SIZE;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return DEFAULT_HUD_FONT_SIZE;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return DEFAULT_HUD_FONT_SIZE;
    };
    val.get("voice_hud_font_size")
        .and_then(|v| v.as_f64())
        .map(|v| ((v as f32) * 2.0).round() / 2.0)
        .map(|v| v.clamp(MIN_HUD_FONT_SIZE, MAX_HUD_FONT_SIZE))
        .unwrap_or(DEFAULT_HUD_FONT_SIZE)
}

pub(crate) fn save_voice_hud_font_size(size: f32) {
    let Some(path) = agent_ui_prefs_path() else {
        return;
    };
    let clamped = ((size.clamp(MIN_HUD_FONT_SIZE, MAX_HUD_FONT_SIZE) * 2.0).round() / 2.0) as f64;
    let mut obj = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    obj.insert("voice_hud_font_size".into(), serde_json::Value::from(clamped));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
        let _ = std::fs::write(&path, format!("{serialized}\n"));
    }
}

pub(crate) fn load_voice_hud_size() -> VoiceHudSize {
    let Some(path) = agent_ui_prefs_path() else {
        return VoiceHudSize::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return VoiceHudSize::default();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return VoiceHudSize::default();
    };
    let width = val
        .get("voice_hud_width")
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .unwrap_or(DEFAULT_HUD_WIDTH);
    let height = val
        .get("voice_hud_height")
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .unwrap_or(DEFAULT_HUD_HEIGHT);
    VoiceHudSize::clamped(width, height)
}

pub(crate) fn save_voice_hud_size(size: VoiceHudSize) {
    let Some(path) = agent_ui_prefs_path() else {
        return;
    };
    let clamped = VoiceHudSize::clamped(size.width, size.height);
    let mut obj = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    obj.insert("voice_hud_width".into(), serde_json::Value::from(clamped.width as u32));
    obj.insert("voice_hud_height".into(), serde_json::Value::from(clamped.height as u32));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
        let _ = std::fs::write(&path, format!("{serialized}\n"));
    }
}

pub(crate) const DEFAULT_VOICE_HUD_DURATION_SECS: Option<u64> = Some(30);
pub(crate) const VOICE_HUD_DURATION_OPTIONS: &[Option<u64>] =
    &[Some(15), Some(30), Some(60), Some(300), Some(600), None];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VoicePrefs {
    pub(crate) voice_reply: bool,
    pub(crate) hud_duration_secs: Option<u64>,
    /// Pixel avatar replacing the Yu mark; `None` keeps the mark.
    pub(crate) avatar: Option<&'static str>,
}

impl Default for VoicePrefs {
    fn default() -> Self {
        Self {
            voice_reply: true,
            hud_duration_secs: DEFAULT_VOICE_HUD_DURATION_SECS,
            avatar: None,
        }
    }
}

fn agent_ui_prefs_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/yuos/agent-ui.json"))
}

pub(crate) fn read_agent_ui_prefs() -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(agent_ui_prefs_path()?).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Changes some Agent UI preferences, keeping the others.
pub(crate) fn update_agent_ui_prefs(change: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
    let Some(path) = agent_ui_prefs_path() else {
        return;
    };
    let mut prefs = read_agent_ui_prefs()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    change(&mut prefs);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(prefs)) {
        let _ = std::fs::write(&path, format!("{serialized}\n"));
    }
}

pub(crate) fn load_voice_prefs() -> VoicePrefs {
    let Some(path) = agent_ui_prefs_path() else {
        return VoicePrefs::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return VoicePrefs::default();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return VoicePrefs::default();
    };
    let voice_reply = val
        .get("voice_reply")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let hud_duration_secs = match val.get("voice_hud_duration_secs").and_then(|v| v.as_u64()) {
        Some(0) => None,
        Some(secs) => Some(secs),
        None => DEFAULT_VOICE_HUD_DURATION_SECS,
    };
    let avatar = val
        .get("agent_avatar")
        .and_then(|v| v.as_str())
        .and_then(crate::avatar::find)
        .map(|a| a.id.as_str());
    VoicePrefs {
        voice_reply,
        hud_duration_secs,
        avatar,
    }
}

pub(crate) fn save_voice_prefs(prefs: VoicePrefs) {
    let Some(path) = agent_ui_prefs_path() else {
        return;
    };
    let mut obj = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    obj.insert("voice_reply".into(), serde_json::Value::Bool(prefs.voice_reply));
    obj.insert(
        "voice_hud_duration_secs".into(),
        serde_json::Value::from(prefs.hud_duration_secs.unwrap_or(0)),
    );
    match prefs.avatar {
        Some(id) => obj.insert("agent_avatar".into(), serde_json::Value::String(id.into())),
        None => obj.remove("agent_avatar"),
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
        let _ = std::fs::write(&path, format!("{serialized}\n"));
    }
}

fn resize_layer_surface(id: SurfaceId, width: u32, height: u32) -> Task<Message> {
    // Use iced::window::resize -> SctkWinitWindow::request_surface_size rather than
    // layer_surface::set_size: the latter omits wp_viewport.set_destination (breaking
    // fractional-scale geometry in Hyprland) and synthesizes Configure with `(w, w)`.
    window::resize(id, Size::new(width as f32, height as f32))
}

fn screen_workarea(anchor: Option<PanelAnchor>) -> (i32, i32) {
    if let Some(pa) = anchor
        && pa.screen_width >= 400
        && pa.screen_height >= 400
    {
        let thick = if !pa.auto_hide {
            pa.bar_thickness.max(0)
        } else {
            0
        };
        return match pa.position {
            PanelPosition::Left | PanelPosition::Right => {
                ((pa.screen_width - thick).max(400), pa.screen_height)
            }
            PanelPosition::Top | PanelPosition::Bottom => {
                (pa.screen_width, (pa.screen_height - thick).max(400))
            }
        };
    }
    if let Some(sock) = hyprland_socket_path()
        && let Some(raw) = hyprland_ipc(&sock, "j/monitors")
        && let Ok(monitors) = serde_json::from_str::<Vec<serde_json::Value>>(&raw)
    {
        let mon = monitors
            .iter()
            .find(|m| m.get("focused").and_then(|v| v.as_bool()).unwrap_or(false))
            .or_else(|| monitors.first());
        if let Some(m) = mon {
            let w = m.get("width").and_then(|v| v.as_f64()).unwrap_or(1536.0);
            let h = m.get("height").and_then(|v| v.as_f64()).unwrap_or(1024.0);
            let scale = m.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.0).max(0.5);
            let res = m.get("reserved").and_then(|v| v.as_array());
            let r = |idx: usize| -> i32 {
                res.and_then(|a| a.get(idx)).and_then(|v| v.as_i64()).unwrap_or(0) as i32
            };
            let uw = ((w / scale).round() as i32 - r(0) - r(2)).max(400);
            let uh = ((h / scale).round() as i32 - r(1) - r(3)).max(400);
            return (uw, uh);
        }
    }
    (1536, 980)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelAnchor {
    pub(crate) position: PanelPosition,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) bar_thickness: i32,
    pub(crate) auto_hide: bool,
    pub(crate) screen_width: i32,
    pub(crate) screen_height: i32,
}

fn panel_anchor_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-panel-anchor.json"))
}

fn panel_socket_from_anchor(val: &serde_json::Value) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    let raw = val.get("socket").and_then(|v| v.as_str())?;
    let candidate = PathBuf::from(raw);
    if candidate.parent() == Some(dir.as_path())
        && candidate
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("yuos-agent-panel") && n.ends_with(".sock"))
    {
        Some(candidate)
    } else {
        None
    }
}

fn panel_socket_path() -> Option<PathBuf> {
    if let Some(anchor_path) = panel_anchor_path()
        && let Ok(raw) = std::fs::read_to_string(anchor_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(sock) = panel_socket_from_anchor(&val).or_else(|| {
            let screens = val.get("screens").and_then(serde_json::Value::as_object)?;
            let focused = focused_monitor_name();
            let primary = val
                .get("primaryScreenName")
                .and_then(serde_json::Value::as_str);
            let selected = focused
                .as_deref()
                .and_then(|name| screens.get(name))
                .filter(|item| item.get("visible").and_then(|v| v.as_bool()).unwrap_or(false))
                .or_else(|| {
                    primary
                        .and_then(|name| screens.get(name))
                        .filter(|item| item.get("visible").and_then(|v| v.as_bool()).unwrap_or(false))
                })?;
            panel_socket_from_anchor(selected)
        })
    {
        return Some(sock);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-panel.sock"))
}

#[derive(Debug, Default)]
struct PanelBridge {
    stream: Option<StdUnixStream>,
    socket_path: Option<PathBuf>,
    last_phase: Option<&'static str>,
    output_handles: HashMap<String, WlOutput>,
    selected_output: Option<WlOutput>,
}

impl PanelBridge {
    fn connect_to(&mut self, target: Option<PathBuf>) -> bool {
        let Some(path) = target.or_else(panel_socket_path) else {
            return false;
        };
        if self.stream.is_some() && self.socket_path.as_ref() == Some(&path) {
            return true;
        }
        self.stream = None;
        self.socket_path = None;
        let Ok(stream) = StdUnixStream::connect(&path) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(50)));
        self.stream = Some(stream);
        self.socket_path = Some(path);
        true
    }

    fn report(&mut self, phase: &'static str, peak: f32) {
        if phase != "listening" && self.last_phase == Some(phase) && self.stream.is_some() {
            return;
        }
        if phase == "idle" && self.stream.is_none() && self.last_phase.is_none() {
            return;
        }
        let clamped = if phase == "listening" {
            peak.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let payload = format!("{{\"phase\":\"{phase}\",\"peak\":{clamped:.3}}}\n");
        if self.connect_to(None) {
            if let Some(stream) = self.stream.as_mut() {
                if stream.write_all(payload.as_bytes()).is_ok() {
                    self.last_phase = Some(phase);
                    return;
                }
            }
            self.stream = None;
            self.socket_path = None;
            if phase != "idle" && self.connect_to(None) {
                if let Some(stream) = self.stream.as_mut() {
                    if stream.write_all(payload.as_bytes()).is_ok() {
                        self.last_phase = Some(phase);
                        return;
                    }
                }
                self.stream = None;
                self.socket_path = None;
            }
        }
        if phase == "idle" {
            self.last_phase = Some("idle");
        }
    }

    fn read_anchor(&mut self) -> Option<PanelAnchor> {
        self.selected_output = None;
        let path = panel_anchor_path()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let focused_screen = focused_monitor_name();
        let screens = val.get("screens").and_then(serde_json::Value::as_object);
        let primary_screen = val
            .get("primaryScreenName")
            .and_then(serde_json::Value::as_str);
        let (screen_name, anchor) = focused_screen
            .as_deref()
            .and_then(|name| screens.and_then(|items| items.get(name)).map(|item| (name, item)))
            .filter(|(_, item)| item.get("visible").and_then(|v| v.as_bool()).unwrap_or(false))
            .or_else(|| {
                primary_screen
                    .and_then(|name| screens.and_then(|items| items.get(name)).map(|item| (name, item)))
                    .filter(|(_, item)| item.get("visible").and_then(|v| v.as_bool()).unwrap_or(false))
            })
            .or_else(|| {
                val.get("visible")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    .then(|| {
                        (
                            val.get("screenName")
                                .and_then(|v| v.as_str())
                                .or(focused_screen.as_deref())
                                .or(primary_screen)
                                .unwrap_or(""),
                            &val,
                        )
                    })
            })?;
        self.selected_output = self.output_handles.get(screen_name).cloned();
        // Best-effort connect/rebind to the panel voice socket (e.g. after a shell reload);
        // keep docking to the visible panel even if the animation socket is temporarily unavailable.
        let _ = self.connect_to(panel_socket_from_anchor(anchor));
        let position = match anchor.get("position").and_then(|v| v.as_str()).unwrap_or("top") {
            "bottom" => PanelPosition::Bottom,
            "left" => PanelPosition::Left,
            "right" => PanelPosition::Right,
            _ => PanelPosition::Top,
        };
        Some(PanelAnchor {
            position,
            x: anchor.get("x").and_then(|v| v.as_i64()).unwrap_or(8) as i32,
            y: anchor.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            bar_thickness: anchor.get("barThickness").and_then(|v| v.as_i64()).unwrap_or(44) as i32,
            auto_hide: anchor.get("autoHide").and_then(|v| v.as_bool()).unwrap_or(false),
            screen_width: anchor.get("screenWidth").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            screen_height: anchor.get("screenHeight").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
        })
    }

    fn set_output_handle(&mut self, name: String, output: WlOutput) {
        self.output_handles.insert(name, output);
    }

    fn take_output_handle(&mut self) -> Option<WlOutput> {
        self.selected_output.take()
    }
}

/// Scale of the focused monitor, so pixel art can land on whole device pixels.
pub(crate) fn monitor_scale() -> f32 {
    hyprland_socket_path()
        .and_then(|sock| hyprland_ipc(&sock, "j/monitors"))
        .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(&raw).ok())
        .and_then(|monitors| {
            monitors
                .iter()
                .find(|monitor| monitor.get("focused").and_then(|v| v.as_bool()).unwrap_or(false))
                .and_then(|monitor| monitor.get("scale").and_then(|v| v.as_f64()))
        })
        .map_or(1.0, |scale| scale as f32)
}

fn focused_monitor_name() -> Option<String> {
    let sock = hyprland_socket_path()?;
    let raw = hyprland_ipc(&sock, "j/monitors")?;
    let monitors: Vec<serde_json::Value> = serde_json::from_str(&raw).ok()?;
    monitors
        .iter()
        .find(|monitor| monitor.get("focused").and_then(|v| v.as_bool()).unwrap_or(false))
        .and_then(|monitor| monitor.get("name").and_then(|v| v.as_str()))
        .map(str::to_string)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayKind {
    Voice,
    LiveVoice,
    Dictation,
}

impl OverlayKind {
    const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Voice => (356, 520),
            Self::LiveVoice => (432, 86),
            Self::Dictation => (72, 72),
        }
    }

    const fn anchor(self) -> Anchor {
        match self {
            Self::Dictation => Anchor::BOTTOM,
            Self::LiveVoice => Anchor::TOP,
            Self::Voice => Anchor::TOP.union(Anchor::RIGHT),
        }
    }

    const fn margin(self) -> IcedMargin {
        match self {
            Self::Dictation => IcedMargin {
                top: 0,
                right: 0,
                bottom: 72,
                left: 0,
            },
            Self::LiveVoice => IcedMargin {
                top: 14,
                right: 0,
                bottom: 0,
                left: 0,
            },
            Self::Voice => IcedMargin {
                top: 10,
                right: 14,
                bottom: 0,
                left: 0,
            },
        }
    }
}

fn control_socket_path(dictation: bool) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join(if dictation {
        "yuos-dictation-overlay.sock"
    } else {
        "yuos-agent-overlay.sock"
    }))
}

fn ptt_state_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-overlay.ptt"))
}

fn send_socket_command(cmd: &str, dictation: bool) -> bool {
    let Some(path) = control_socket_path(dictation) else {
        return false;
    };
    let Ok(mut stream) = StdUnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
    stream.write_all(cmd.as_bytes()).is_ok()
}

pub(crate) fn is_daemon_running(dictation: bool) -> bool {
    let Some(path) = control_socket_path(dictation) else {
        return false;
    };
    StdUnixStream::connect(path).is_ok()
}

pub(crate) fn send_ptt_start() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "pressed");
    }
    send_socket_command("voice-start\n", false)
}

pub(crate) fn send_ptt_start_temp() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "pressed");
    }
    send_socket_command("voice-start-temp\n", false)
}

pub(crate) fn send_ptt_stop() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "released");
    }
    send_socket_command("voice-stop\n", false)
}

pub(crate) fn send_dictation_toggle() -> bool {
    send_socket_command("dictation-toggle\n", true)
}

pub(crate) fn send_live_voice_toggle() -> bool {
    send_socket_command("live-voice-toggle\n", false)
}

pub(crate) fn send_wake_reload() -> bool {
    send_socket_command("wake-reload\n", false)
}

pub(crate) fn is_ptt_released() -> bool {
    ptt_state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| s.trim() == "released")
}

fn app_control_socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-app.sock"))
}

pub(crate) fn send_open_in_app(session_id: Option<&str>) -> bool {
    let payload = match session_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => format!("open-session {id}\n"),
        None => "open-session\n".to_string(),
    };
    send_app_command(&payload)
}

/// Clears what the Agent drew on the desktop; false when there was nothing.
pub(crate) fn clear_canvas() -> bool {
    std::process::Command::new("/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell")
        .args(["ipc", "-p"])
        .arg("/usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/shell.qml")
        .args(["call", "--", "agentCanvas", "clear"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|output| output.stdout.trim_ascii() == b"cleared")
}

pub(crate) fn send_app_command(payload: &str) -> bool {
    let Some(path) = app_control_socket_path() else {
        return false;
    };
    let Ok(mut stream) = StdUnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(250)));
    if stream.write_all(payload.as_bytes()).is_err() {
        return false;
    }
    focus_agent_window();
    true
}

fn hyprland_socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    let hypr_dir = dir.join("hypr");
    if let Some(sig) = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").filter(|v| !v.is_empty()) {
        let candidate = hypr_dir.join(sig).join(".socket.sock");
        if StdUnixStream::connect(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    let entries = std::fs::read_dir(&hypr_dir).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join(".socket.sock");
        if StdUnixStream::connect(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

fn hyprland_ipc(socket: &PathBuf, cmd: &str) -> Option<String> {
    let mut stream = StdUnixStream::connect(socket).ok()?;
    let timeout = Some(std::time::Duration::from_millis(400));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    stream.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    Some(out)
}

pub(crate) fn focus_agent_window() {
    let Some(sock) = hyprland_socket_path() else {
        return;
    };
    let Some(raw) = hyprland_ipc(&sock, "j/clients") else {
        return;
    };
    let Ok(clients) = serde_json::from_str::<Vec<serde_json::Value>>(&raw) else {
        return;
    };
    let addr = clients.iter().find_map(|client| {
        let cls = client.get("class").and_then(|v| v.as_str()).unwrap_or("");
        let init = client
            .get("initialClass")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let matches = [cls, init].iter().any(|c| {
            let lower = c.to_ascii_lowercase();
            lower == "com.yuos.agent" || lower == "yuos-agent-ui"
        });
        if !matches {
            return None;
        }
        let addr = client.get("address")?.as_str()?;
        addr.starts_with("0x")
            .then_some(addr)
            .filter(|a| a[2..].chars().all(|ch| ch.is_ascii_hexdigit()))
            .map(str::to_string)
    });
    if let Some(addr) = addr {
        let eval = format!(
            "eval local w = hl.get_window('address:{addr}'); if w then hl.dispatch(hl.dsp.window.alter_zorder({{ mode = 'top', window = w }})); hl.dispatch(hl.dsp.focus({{ window = w }})) end"
        );
        let _ = hyprland_ipc(&sock, &eval);
    }
}

pub(crate) fn app_control_subscription() -> Subscription<AppCommand> {
    Subscription::run(app_control_stream)
}

fn app_control_stream() -> impl futures::Stream<Item = AppCommand> {
    async_stream::stream! {
        let Some(path) = app_control_socket_path() else {
            futures::future::pending::<()>().await;
            return;
        };
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = UnixListener::bind(&path) else {
            futures::future::pending::<()>().await;
            return;
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let mut buf = String::new();
            if stream.read_to_string(&mut buf).await.is_err() {
                continue;
            }
            for line in buf.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("open-session") {
                    let id = rest.trim();
                    let session_id = (!id.is_empty()).then(|| id.to_string());
                    yield AppCommand::OpenSession(session_id);
                } else if let Some(rest) = trimmed.strip_prefix("open-automations") {
                    let id = rest.trim();
                    let job_id = (!id.is_empty()).then(|| id.to_string());
                    yield AppCommand::OpenAutomations(job_id);
                } else if let Some(rest) = trimmed.strip_prefix("open-view") {
                    let view = rest.trim();
                    if !view.is_empty() {
                        yield AppCommand::OpenView(view.to_string());
                    }
                } else if let Some(paths) = crate::workspace_share::parse_command(trimmed) {
                    yield AppCommand::ShareToWorkspace(paths);
                }
            }
        }
    }
}

pub(crate) fn control_subscription(dictation: bool) -> Subscription<OverlayCommand> {
    Subscription::run_with(dictation, |dictation| control_stream(*dictation))
}

fn control_stream(dictation: bool) -> impl futures::Stream<Item = OverlayCommand> {
    async_stream::stream! {
        let Some(path) = control_socket_path(dictation) else {
            futures::future::pending::<()>().await;
            return;
        };
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = UnixListener::bind(&path) else {
            futures::future::pending::<()>().await;
            return;
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let mut buf = String::new();
            if stream.read_to_string(&mut buf).await.is_err() {
                continue;
            }
            for line in buf.lines() {
                let cmd = match line.trim() {
                    "voice-start" => Some(OverlayCommand::VoiceStart),
                    "voice-start-temp" => Some(OverlayCommand::VoiceStartTemporary),
                    "voice-stop" => Some(OverlayCommand::VoiceStop),
                    "live-voice-toggle" => Some(OverlayCommand::LiveVoiceToggle),
                    "dictation-toggle" => Some(OverlayCommand::DictationToggle),
                    "wake-reload" => Some(OverlayCommand::WakeReload),
                    _ => None,
                };
                if let Some(cmd) = cmd {
                    yield cmd;
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DeferredSubmit {
    pub(crate) session_index: usize,
    pub(crate) prompt: String,
    pub(crate) context: Option<String>,
    pub(crate) activation_generation: u64,
    pub(crate) voice_reply: bool,
}

#[derive(Debug)]
pub(crate) struct OverlayState {
    visible: bool,
    surface_id: Option<SurfaceId>,
    kind: Option<OverlayKind>,
    activation_generation: u64,
    pending_context: Option<String>,
    stream_context_generation: Option<u64>,
    auto_submit: bool,
    deferred_submit: Option<DeferredSubmit>,
    file_picker_open: bool,
    panel: PanelBridge,
    panel_anchor: Option<PanelAnchor>,
    hud_size: VoiceHudSize,
    hud_font_size: f32,
    voice_margin: IcedMargin,
    live_sheet_expanded: bool,
    /// Live Voice with a chosen character: the character alone on a full-screen stage.
    stage: Option<LiveStage>,
}

impl OverlayState {
    pub(crate) fn new(visible: bool, context: Option<String>, auto_submit: bool) -> Self {
        Self {
            visible,
            surface_id: None,
            kind: None,
            activation_generation: 0,
            pending_context: context,
            stream_context_generation: None,
            auto_submit,
            deferred_submit: None,
            file_picker_open: false,
            panel: PanelBridge::default(),
            panel_anchor: None,
            hud_size: load_voice_hud_size(),
            hud_font_size: load_voice_hud_font_size(),
            voice_margin: IcedMargin::default(),
            live_sheet_expanded: false,
            stage: None,
        }
    }

    pub(crate) fn hud_size(&self) -> VoiceHudSize {
        self.hud_size
    }

    pub(crate) fn hud_font_size(&self) -> f32 {
        self.hud_font_size
    }

    pub(crate) fn set_output_handle(&mut self, name: String, output: WlOutput) {
        self.panel.set_output_handle(name, output);
    }

    pub(crate) fn adjust_hud_font_size(&mut self, delta: f32) {
        let next = ((self.hud_font_size + delta) * 2.0).round() / 2.0;
        let clamped = next.clamp(MIN_HUD_FONT_SIZE, MAX_HUD_FONT_SIZE);
        if (clamped - self.hud_font_size).abs() >= 0.05 {
            self.hud_font_size = clamped;
            save_voice_hud_font_size(clamped);
        }
    }

    pub(crate) fn set_hud_size(&mut self, size: VoiceHudSize) {
        self.hud_size = self.clamp_hud_size(size.width, size.height);
    }

    pub(crate) fn max_hud_size(&self) -> (f32, f32) {
        let (usable_w, usable_h) = screen_workarea(self.panel_anchor);
        if self.kind == Some(OverlayKind::LiveVoice) {
            let avail_w = (usable_w - 24).max(436);
            let avail_h = (usable_h - self.voice_margin.top - 24).max(280);
            let max_w = ((avail_w - 56) as f32).clamp(380.0, MAX_HUD_WIDTH);
            let max_h = ((avail_h - 120) as f32).max(MIN_HUD_HEIGHT);
            (max_w, max_h)
        } else {
            let avail_w =
                (usable_w - self.voice_margin.left.max(self.voice_margin.right) - 16).max(280);
            let avail_h =
                (usable_h - self.voice_margin.top.max(self.voice_margin.bottom) - 24).max(260);
            let max_w = ((avail_w - 28) as f32).clamp(MIN_HUD_WIDTH, MAX_HUD_WIDTH);
            let max_h = ((avail_h - 30) as f32).max(MIN_HUD_HEIGHT);
            (max_w, max_h)
        }
    }

    pub(crate) fn drag_surface_dimensions(&self) -> (u32, u32) {
        let (max_w, max_h) = self.max_hud_size();
        self.voice_surface_dimensions(VoiceHudSize {
            width: max_w,
            height: max_h,
        })
    }

    pub(crate) fn clamp_hud_size(&self, width: f32, height: f32) -> VoiceHudSize {
        let (max_w, max_h) = self.max_hud_size();
        let min_w = if self.kind == Some(OverlayKind::LiveVoice) {
            380.0
        } else {
            MIN_HUD_WIDTH
        };
        VoiceHudSize {
            width: width.clamp(min_w, max_w).round(),
            height: height.clamp(MIN_HUD_HEIGHT, max_h).round(),
        }
    }

    pub(crate) fn resize_corner(&self) -> ResizeCorner {
        if self.kind == Some(OverlayKind::LiveVoice) {
            return ResizeCorner::BottomRight;
        }
        match self.panel_anchor.map(|pa| pa.position) {
            Some(PanelPosition::Bottom) => ResizeCorner::TopRight,
            Some(PanelPosition::Right) => ResizeCorner::BottomLeft,
            _ => ResizeCorner::BottomRight,
        }
    }

    fn live_voice_dimensions(&self, size: VoiceHudSize, expanded: bool) -> (u32, u32) {
        if !expanded {
            return (448, 98);
        }
        let (usable_w, usable_h) = screen_workarea(self.panel_anchor);
        let max_w = (usable_w - 24).max(400) as u32;
        let max_h = (usable_h - self.voice_margin.top - 12).max(240) as u32;
        let sheet_w = size.width.max(380.0).round() as u32;
        let w = (sheet_w + 56).min(max_w);
        let h = (size.height.round() as u32 + 120).min(max_h);
        (w, h)
    }

    fn voice_surface_dimensions(&self, size: VoiceHudSize) -> (u32, u32) {
        if self.kind == Some(OverlayKind::LiveVoice) {
            return self.live_voice_dimensions(size, self.live_sheet_expanded);
        }
        let (usable_w, usable_h) = screen_workarea(self.panel_anchor);
        let max_w = (usable_w - self.voice_margin.left.max(self.voice_margin.right) - 8).max(280) as u32;
        let max_h = (usable_h - self.voice_margin.top.max(self.voice_margin.bottom) - 8).max(200) as u32;
        let (w, h) = (size.width.round() as u32 + 28, size.height.round() as u32 + 30);
        (w.min(max_w), h.min(max_h))
    }

    pub(crate) fn begin_voice_resize(&mut self) -> Task<Message> {
        let Some(id) = self.surface_id else {
            return Task::none();
        };
        if !matches!(self.kind, Some(OverlayKind::Voice | OverlayKind::LiveVoice)) {
            return Task::none();
        }
        let (drag_w, drag_h) = self.drag_surface_dimensions();
        resize_layer_surface(id, drag_w, drag_h)
    }

    pub(crate) fn restore_voice_surface(&self) -> Task<Message> {
        let Some(id) = self.surface_id else {
            return Task::none();
        };
        if !matches!(self.kind, Some(OverlayKind::Voice | OverlayKind::LiveVoice)) {
            return Task::none();
        }
        let (w, h) = self.voice_surface_dimensions(self.hud_size);
        resize_layer_surface(id, w, h)
    }

    pub(crate) fn commit_voice_resize(&mut self, size: VoiceHudSize) -> Task<Message> {
        let clamped = self.clamp_hud_size(size.width, size.height);
        self.hud_size = clamped;
        save_voice_hud_size(clamped);
        self.restore_voice_surface()
    }

    pub(crate) fn open_live_voice(&mut self, expanded: bool) -> Task<Message> {
        self.live_sheet_expanded = expanded;
        if self.visible && self.kind == Some(OverlayKind::LiveVoice) && self.surface_id.is_some() {
            if self.stage.is_some() {
                return Task::none();
            }
            let (w, h) = self.live_voice_dimensions(self.hud_size, expanded);
            return resize_layer_surface(self.surface_id.unwrap(), w, h);
        }
        self.open_kind(OverlayKind::LiveVoice)
    }

    pub(crate) fn sync_live_voice_surface(&mut self, expanded: bool) -> Task<Message> {
        if self.kind != Some(OverlayKind::LiveVoice) {
            return Task::none();
        }
        if self.live_sheet_expanded == expanded {
            return Task::none();
        }
        self.live_sheet_expanded = expanded;
        let Some(id) = self.surface_id else {
            return Task::none();
        };
        if self.stage.is_some() {
            return Task::none();
        }
        let (w, h) = self.live_voice_dimensions(self.hud_size, expanded);
        resize_layer_surface(id, w, h)
    }

    pub(crate) fn stage(&self) -> Option<&LiveStage> {
        self.stage.as_ref()
    }

    /// The stage surface got its size from the compositor.
    pub(crate) fn stage_sized(&mut self, id: SurfaceId, size: Size) -> Task<Message> {
        if self.surface_id != Some(id) {
            return Task::none();
        }
        let Some(stage) = self.stage.as_mut() else {
            return Task::none();
        };
        stage.set_size(size);
        live_stage::input_zone(id, Some(stage.zone()))
    }

    pub(crate) fn stage_pointer(&mut self, position: Point) {
        if let Some(stage) = self.stage.as_mut() {
            stage.pointer(position);
        }
    }

    pub(crate) fn stage_left(&mut self) {
        if let Some(stage) = self.stage.as_mut() {
            stage.left();
        }
    }

    /// While the character is held, the whole stage takes input so the drag
    /// follows the pointer anywhere.
    pub(crate) fn stage_press(&mut self) -> Task<Message> {
        let (Some(stage), Some(id)) = (self.stage.as_mut(), self.surface_id) else {
            return Task::none();
        };
        if stage.press() {
            live_stage::input_zone(id, None)
        } else {
            Task::none()
        }
    }

    /// Ends a press on the character: true when it was a click, not a drag.
    pub(crate) fn stage_release(&mut self) -> (bool, Task<Message>) {
        let (Some(stage), Some(id)) = (self.stage.as_mut(), self.surface_id) else {
            return (false, Task::none());
        };
        match stage.release() {
            Some(moved) => (!moved, live_stage::input_zone(id, Some(stage.zone()))),
            None => (false, Task::none()),
        }
    }

    pub(crate) fn report_panel_voice(&mut self, phase: &'static str, peak: f32) {
        self.panel.report(phase, peak);
    }

    pub(crate) fn refresh_panel_anchor(&mut self) -> bool {
        self.panel_anchor = self.panel.read_anchor();
        self.panel_anchor.is_some()
    }

    pub(crate) fn is_panel_docked(&self) -> bool {
        self.panel_anchor.is_some()
    }

    pub(crate) fn panel_position(&self) -> Option<PanelPosition> {
        self.panel_anchor.map(|a| a.position)
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn is_voice_hud(&self) -> bool {
        self.visible
            && matches!(
                self.kind,
                Some(OverlayKind::Voice | OverlayKind::LiveVoice | OverlayKind::Dictation)
            )
    }

    pub(crate) fn is_live_voice_hud(&self) -> bool {
        self.visible && self.kind == Some(OverlayKind::LiveVoice)
    }

    pub(crate) fn is_dictation_hud(&self) -> bool {
        self.visible && self.kind == Some(OverlayKind::Dictation)
    }

    pub(crate) fn is_surface(&self, id: SurfaceId) -> bool {
        self.surface_id == Some(id)
    }

    pub(crate) fn activation_generation(&self) -> u64 {
        self.activation_generation
    }

    pub(crate) fn pending_context(&self) -> Option<&str> {
        self.pending_context.as_deref()
    }

    pub(crate) fn set_pending_context(&mut self, context: Option<String>) {
        self.pending_context = context;
    }

    pub(crate) fn auto_submit(&self) -> bool {
        self.auto_submit
    }

    pub(crate) fn take_auto_submit(&mut self) -> bool {
        std::mem::take(&mut self.auto_submit)
    }

    pub(crate) fn defer_submit(&mut self, session_index: usize, prompt: String, voice_reply: bool) {
        self.deferred_submit = Some(DeferredSubmit {
            session_index,
            prompt,
            context: self.pending_context.clone(),
            activation_generation: self.activation_generation,
            voice_reply,
        });
    }

    pub(crate) fn take_deferred_submit(&mut self) -> Option<DeferredSubmit> {
        self.deferred_submit.take()
    }

    pub(crate) fn begin_stream_context(&mut self, has_context: bool) {
        self.stream_context_generation = has_context.then_some(self.activation_generation);
    }

    pub(crate) fn consume_stream_context(&mut self) {
        if self.stream_context_generation == Some(self.activation_generation) {
            self.pending_context = None;
        }
        self.stream_context_generation = None;
    }

    pub(crate) fn begin_activation(&mut self, activation: OverlayActivation) {
        self.activation_generation = self.activation_generation.wrapping_add(1);
        self.pending_context = activation.context;
        self.auto_submit = activation.query.is_some();
    }

    pub(crate) fn file_picker_open(&self) -> bool {
        self.file_picker_open
    }

    pub(crate) fn set_file_picker_open(&mut self, open: bool) {
        self.file_picker_open = open;
    }

    pub(crate) fn open_kind(&mut self, kind: OverlayKind) -> Task<Message> {
        if self.visible && self.kind == Some(kind) && self.surface_id.is_some() {
            return Task::none();
        }
        if matches!(kind, OverlayKind::Voice | OverlayKind::LiveVoice) {
            self.panel_anchor = self.panel.read_anchor();
            // The voice card docks to the panel's Agent button.
            if kind == OverlayKind::Voice && self.panel_anchor.is_none() {
                return Task::none();
            }
        }
        let mut tasks = Vec::new();
        if let Some(old_id) = self.surface_id.take() {
            tasks.push(destroy_layer_surface(old_id));
        }
        let id = SurfaceId::unique();
        self.surface_id = Some(id);
        self.kind = Some(kind);
        self.visible = true;
        self.stage = None;
        if matches!(kind, OverlayKind::Voice | OverlayKind::LiveVoice) {
            self.hud_size = load_voice_hud_size();
            self.hud_font_size = load_voice_hud_font_size();
            crate::avatar::set_scale(monitor_scale());
        }
        if kind == OverlayKind::LiveVoice && load_voice_prefs().avatar.is_some() {
            tasks.push(self.open_stage(id));
            return Task::batch(tasks);
        }
        let (mut width, mut height, anchor, margin) = if kind == OverlayKind::LiveVoice {
            let top = match self.panel_anchor {
                Some(pa) if pa.position == PanelPosition::Top && pa.auto_hide => {
                    pa.bar_thickness.max(0)
                }
                _ => 2,
            };
            let margin = IcedMargin { top, left: 0, right: 0, bottom: 0 };
            self.voice_margin = margin;
            let (w, h) = self.live_voice_dimensions(self.hud_size, self.live_sheet_expanded);
            (w, h, Anchor::TOP, margin)
        } else if let (OverlayKind::Voice, Some(pa)) = (kind, self.panel_anchor) {
            let (usable_w, usable_h) = screen_workarea(self.panel_anchor);
            let w = (self.hud_size.width.round() as u32 + 28).min((usable_w - 8).max(280) as u32);
            let h = (self.hud_size.height.round() as u32 + 30).min((usable_h - 8).max(200) as u32);
            let bar_offset = if pa.auto_hide { pa.bar_thickness.max(0) } else { 0 };
            let (anchor, margin) = match pa.position {
                PanelPosition::Top => {
                    let raw_left = (pa.x - 8).max(0);
                    let left = if pa.screen_width > w as i32 {
                        raw_left.min((usable_w - w as i32).max(0))
                    } else {
                        raw_left
                    };
                    (
                        Anchor::TOP.union(Anchor::LEFT),
                        IcedMargin { top: bar_offset, left, right: 0, bottom: 0 },
                    )
                }
                PanelPosition::Bottom => {
                    let raw_left = (pa.x - 8).max(0);
                    let left = if pa.screen_width > w as i32 {
                        raw_left.min(pa.screen_width - w as i32)
                    } else {
                        raw_left
                    };
                    (
                        Anchor::BOTTOM.union(Anchor::LEFT),
                        IcedMargin { top: 0, left, right: 0, bottom: bar_offset },
                    )
                }
                PanelPosition::Left => {
                    let raw_top = (pa.y - 6).max(0);
                    let top = if pa.screen_height > h as i32 {
                        raw_top.min((usable_h - h as i32).max(0))
                    } else {
                        raw_top
                    };
                    (
                        Anchor::TOP.union(Anchor::LEFT),
                        IcedMargin { top, left: bar_offset, right: 0, bottom: 0 },
                    )
                }
                PanelPosition::Right => {
                    let raw_top = (pa.y - 6).max(0);
                    let top = if pa.screen_height > h as i32 {
                        raw_top.min(pa.screen_height - h as i32)
                    } else {
                        raw_top
                    };
                    (
                        Anchor::TOP.union(Anchor::RIGHT),
                        IcedMargin { top, left: 0, right: bar_offset, bottom: 0 },
                    )
                }
            };
            self.voice_margin = margin;
            (w, h, anchor, margin)
        } else {
            let (w, h) = kind.dimensions();
            (w, h, kind.anchor(), kind.margin())
        };
        if matches!(kind, OverlayKind::Voice | OverlayKind::LiveVoice) {
            self.hud_size = self.clamp_hud_size(self.hud_size.width, self.hud_size.height);
            (width, height) = self.voice_surface_dimensions(self.hud_size);
        }
        let output = if matches!(kind, OverlayKind::Voice | OverlayKind::LiveVoice)
            && self.panel_anchor.is_some()
        {
            self.panel
                .take_output_handle()
                .map(IcedOutput::Output)
                .unwrap_or_default()
        } else {
            IcedOutput::default()
        };
        tasks.push(get_layer_surface(SctkLayerSurfaceSettings {
            id,
            layer: Layer::Overlay,
            keyboard_interactivity: if kind == OverlayKind::Dictation {
                KeyboardInteractivity::None
            } else {
                KeyboardInteractivity::OnDemand
            },
            anchor,
            output,
            namespace: "yuos-agent".into(),
            margin,
            size: Some((Some(width), Some(height))),
            exclusive_zone: 0,
            size_limits: Limits::NONE
                .min_width(width as f32)
                .max_width(width as f32)
                .min_height(height as f32)
                .max_height(height as f32),
            ..Default::default()
        }));
        Task::batch(tasks)
    }

    /// The character's stage covers the panel's screen; the compositor sizes it.
    fn open_stage(&mut self, id: SurfaceId) -> Task<Message> {
        let (width, height) = screen_workarea(self.panel_anchor);
        let stage = LiveStage::new(Size::new(width as f32, height as f32));
        let zone = stage.zone();
        self.stage = Some(stage);
        let output = self
            .panel
            .take_output_handle()
            .map(IcedOutput::Output)
            .unwrap_or_default();
        get_layer_surface(SctkLayerSurfaceSettings {
            id,
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            input_zone: Some(vec![zone]),
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            output,
            namespace: "yuos-agent".into(),
            margin: IcedMargin::default(),
            size: None,
            exclusive_zone: 0,
            size_limits: Limits::NONE,
        })
    }

    pub(crate) fn close_surface(&mut self) -> Task<Message> {
        let old_id = self.surface_id.take();
        if !self.visible && old_id.is_none() {
            return Task::none();
        }
        self.reset();
        old_id.map(destroy_layer_surface).unwrap_or_else(Task::none)
    }

    pub(crate) fn layer_done_for(&mut self, id: SurfaceId) -> bool {
        if self.surface_id == Some(id) {
            self.reset();
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub(crate) fn layer_done(&mut self) {
        self.reset();
    }

    fn reset(&mut self) {
        self.visible = false;
        self.surface_id = None;
        self.kind = None;
        self.stage = None;
        self.activation_generation = self.activation_generation.wrapping_add(1);
        self.auto_submit = false;
        self.deferred_submit = None;
        self.pending_context = None;
        self.stream_context_generation = None;
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/overlay.rs"));
}
