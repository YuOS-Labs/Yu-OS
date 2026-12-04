use std::io::Write as _;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayKind {
    Voice,
    Dictation,
    Chat,
}

impl OverlayKind {
    const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Voice => (380, 520),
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
        }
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
        let (width, height) = kind.dimensions();
        tasks.push(get_layer_surface(SctkLayerSurfaceSettings {
            id,
            layer: Layer::Overlay,
            keyboard_interactivity: if matches!(kind, OverlayKind::Dictation | OverlayKind::Voice) {
                KeyboardInteractivity::None
            } else {
                KeyboardInteractivity::OnDemand
            },
            anchor: kind.anchor(),
            output: Default::default(),
            namespace: "yuos-agent".into(),
            margin: kind.margin(),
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
