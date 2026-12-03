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
}

fn control_socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-overlay.sock"))
}

fn ptt_state_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(dir.join("yuos-agent-overlay.ptt"))
}

fn send_socket_command(cmd: &str) -> bool {
    let Some(path) = control_socket_path() else {
        return false;
    };
    let Ok(mut stream) = StdUnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
    stream.write_all(cmd.as_bytes()).is_ok()
}

pub(crate) fn is_daemon_running() -> bool {
    let Some(path) = control_socket_path() else {
        return false;
    };
    StdUnixStream::connect(path).is_ok()
}

pub(crate) fn send_ptt_start() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "pressed");
    }
    send_socket_command("voice-start\n")
}

pub(crate) fn send_ptt_stop() -> bool {
    if let Some(state_path) = ptt_state_path() {
        let _ = std::fs::write(state_path, "released");
    }
    send_socket_command("voice-stop\n")
}

pub(crate) fn send_toggle() -> bool {
    send_socket_command("toggle\n")
}

pub(crate) fn is_ptt_released() -> bool {
    ptt_state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| s.trim() == "released")
}

pub(crate) fn control_subscription() -> Subscription<OverlayCommand> {
    Subscription::run(control_stream)
}

fn control_stream() -> impl futures::Stream<Item = OverlayCommand> {
    async_stream::stream! {
        let Some(path) = control_socket_path() else {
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

    pub(crate) fn open(&mut self, id: SurfaceId) -> Task<Message> {
        self.visible = true;
        get_layer_surface(SctkLayerSurfaceSettings {
            id,
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            anchor: Anchor::TOP,
            output: Default::default(),
            namespace: "yuos-agent".into(),
            margin: IcedMargin {
                top: 72,
                ..Default::default()
            },
            size: None,
            exclusive_zone: 0,
            size_limits: Limits::NONE
                .min_width(1.0)
                .min_height(120.0)
                .max_width(560.0)
                .max_height(560.0),
            ..Default::default()
        })
    }

    pub(crate) fn close(&mut self, id: SurfaceId) -> Task<Message> {
        if !self.visible {
            return Task::none();
        }
        self.reset();
        destroy_layer_surface(id)
    }

    pub(crate) fn layer_done(&mut self) {
        self.reset();
    }

    fn reset(&mut self) {
        self.visible = false;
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
