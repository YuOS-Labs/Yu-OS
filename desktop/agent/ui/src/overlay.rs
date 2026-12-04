use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::PathBuf;

use cosmic::app::Task;
use cosmic::iced::{Limits, Subscription};
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::{
    IcedMargin, SctkLayerSurfaceSettings,
};
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    Anchor, KeyboardInteractivity, Layer, destroy_layer_surface, get_layer_surface,
};
use cosmic::iced::window::Id as SurfaceId;
use tokio::io::AsyncReadExt;
use tokio::net::UnixListener;

use crate::Message;
pub(crate) use yuos_sdk::ask_yu::Activation as OverlayActivation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayCommand {
    Open,
    Toggle,
    VoiceStart,
    VoiceStop,
    DictationStart,
    DictationStop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    OpenSession(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelPosition {
    Top,
    Bottom,
    Left,
    Right,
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

fn panel_socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-panel.sock"))
}

fn panel_anchor_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-panel-anchor.json"))
}

#[derive(Debug, Default)]
struct PanelBridge {
    stream: Option<StdUnixStream>,
    last_phase: Option<&'static str>,
}

impl PanelBridge {
    fn connect(&mut self) -> bool {
        if self.stream.is_some() {
            return true;
        }
        let Some(path) = panel_socket_path() else {
            return false;
        };
        let Ok(stream) = StdUnixStream::connect(&path) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(50)));
        self.stream = Some(stream);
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
        if self.connect() {
            if let Some(stream) = self.stream.as_mut() {
                if stream.write_all(payload.as_bytes()).is_ok() {
                    self.last_phase = Some(phase);
                    return;
                }
            }
            self.stream = None;
            if phase != "idle" && self.connect() {
                if let Some(stream) = self.stream.as_mut() {
                    if stream.write_all(payload.as_bytes()).is_ok() {
                        self.last_phase = Some(phase);
                        return;
                    }
                }
                self.stream = None;
            }
        }
        if phase == "idle" {
            self.last_phase = Some("idle");
        }
    }

    fn read_anchor(&mut self) -> Option<PanelAnchor> {
        // Require a live panel socket so we never dock to a stale anchor file.
        if !self.connect() {
            return None;
        }
        let path = panel_anchor_path()?;
        let raw = std::fs::read_to_string(path).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        if !val.get("visible").and_then(|v| v.as_bool()).unwrap_or(false) {
            return None;
        }
        let position = match val.get("position").and_then(|v| v.as_str()).unwrap_or("top") {
            "bottom" => PanelPosition::Bottom,
            "left" => PanelPosition::Left,
            "right" => PanelPosition::Right,
            _ => PanelPosition::Top,
        };
        Some(PanelAnchor {
            position,
            x: val.get("x").and_then(|v| v.as_i64()).unwrap_or(8) as i32,
            y: val.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            bar_thickness: val.get("barThickness").and_then(|v| v.as_i64()).unwrap_or(44) as i32,
            auto_hide: val.get("autoHide").and_then(|v| v.as_bool()).unwrap_or(false),
            screen_width: val.get("screenWidth").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            screen_height: val.get("screenHeight").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayKind {
    Voice,
    Dictation,
    Chat,
}

impl OverlayKind {
    const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Voice => (356, 520),
            Self::Dictation => (72, 72),
            Self::Chat => (480, 460),
        }
    }

    const fn anchor(self) -> Anchor {
        match self {
            Self::Dictation => Anchor::BOTTOM,
            Self::Voice | Self::Chat => Anchor::TOP.union(Anchor::RIGHT),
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
            Self::Voice => IcedMargin {
                top: 10,
                right: 14,
                bottom: 0,
                left: 0,
            },
            Self::Chat => IcedMargin {
                top: 14,
                right: 18,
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

fn dictation_state_path() -> Option<PathBuf> {
    Some(control_socket_path(true)?.with_extension("dictation"))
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

pub(crate) fn send_ptt_stop() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "released");
    }
    send_socket_command("voice-stop\n", false)
}

pub(crate) fn send_toggle() -> bool {
    send_socket_command("toggle\n", false)
}

pub(crate) fn send_dictation_start() -> bool {
    if let Some(path) = dictation_state_path() {
        let _ = std::fs::write(path, "pressed");
    }
    send_socket_command("dictation-start\n", true)
}

pub(crate) fn send_dictation_stop() -> bool {
    if let Some(path) = dictation_state_path() {
        let _ = std::fs::write(path, "released");
    }
    send_socket_command("dictation-stop\n", true)
}

pub(crate) fn is_dictation_released() -> bool {
    dictation_state_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|state| state.trim() == "released")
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
    let Some(path) = app_control_socket_path() else {
        return false;
    };
    let Ok(mut stream) = StdUnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(250)));
    let payload = match session_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => format!("open-session {id}\n"),
        None => "open-session\n".to_string(),
    };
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
                    "open" => Some(OverlayCommand::Open),
                    "toggle" => Some(OverlayCommand::Toggle),
                    "voice-start" => Some(OverlayCommand::VoiceStart),
                    "voice-stop" => Some(OverlayCommand::VoiceStop),
                    "dictation-start" => Some(OverlayCommand::DictationStart),
                    "dictation-stop" => Some(OverlayCommand::DictationStop),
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
        self.visible && matches!(self.kind, Some(OverlayKind::Voice | OverlayKind::Dictation))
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

    pub(crate) fn defer_submit(&mut self, session_index: usize, prompt: String) {
        self.deferred_submit = Some(DeferredSubmit {
            session_index,
            prompt,
            context: self.pending_context.clone(),
            activation_generation: self.activation_generation,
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
        let mut tasks = Vec::new();
        if let Some(old_id) = self.surface_id.take() {
            tasks.push(destroy_layer_surface(old_id));
        }
        let id = SurfaceId::unique();
        self.surface_id = Some(id);
        self.kind = Some(kind);
        self.visible = true;
        if kind == OverlayKind::Voice {
            self.panel_anchor = self.panel.read_anchor();
        }
        let (width, height, anchor, margin) = if kind == OverlayKind::Voice {
            if let Some(pa) = self.panel_anchor {
                let (w, h) = (352u32, 400u32);
                let bar_offset = if pa.auto_hide { pa.bar_thickness.max(0) } else { 0 };
                match pa.position {
                    PanelPosition::Top => {
                        let raw_left = (pa.x - 8).max(0);
                        let left = if pa.screen_width > w as i32 {
                            raw_left.min(pa.screen_width - w as i32)
                        } else {
                            raw_left
                        };
                        (
                            w,
                            h,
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
                            w,
                            h,
                            Anchor::BOTTOM.union(Anchor::LEFT),
                            IcedMargin { top: 0, left, right: 0, bottom: bar_offset },
                        )
                    }
                    PanelPosition::Left => {
                        let raw_top = (pa.y - 6).max(0);
                        let top = if pa.screen_height > h as i32 {
                            raw_top.min(pa.screen_height - h as i32)
                        } else {
                            raw_top
                        };
                        (
                            w,
                            h,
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
                            w,
                            h,
                            Anchor::TOP.union(Anchor::RIGHT),
                            IcedMargin { top, left: 0, right: bar_offset, bottom: 0 },
                        )
                    }
                }
            } else {
                let (w, h) = kind.dimensions();
                (w, h, kind.anchor(), kind.margin())
            }
        } else {
            let (w, h) = kind.dimensions();
            (w, h, kind.anchor(), kind.margin())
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
            output: Default::default(),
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
