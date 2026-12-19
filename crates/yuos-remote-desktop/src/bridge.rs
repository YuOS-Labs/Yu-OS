//! In-session bridge, started as the signed-in user through
//! `yuos-display-session --exec`, so the compositor admits it as an ordinary
//! login client. It captures the output into two sealed memfd buffers with
//! wlr-screencopy, captures the pointer image separately (the RDP client draws
//! the pointer locally, so pointer motion never waits for a frame), injects
//! input through the virtual pointer and keyboard protocols, sizes the
//! virtual output through the compositor's IPC, and shares the clipboard, the
//! session's sound and the client's microphone and camera.

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_cursor_session_v1::{
    self, ExtImageCopyCaptureCursorSessionV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    self, ExtImageCopyCaptureFrameV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;
use xkbcommon::xkb;

use crate::proto::{self, Cursor, Frame, Rect, ToBridge, ToDaemon};
use crate::{camera, clipboard, microphone, sound};

const REFRESH_HZ: u32 = 120;
const RETRY: Duration = Duration::from_millis(100);
const CURSOR_INTERVAL: Duration = Duration::from_millis(16);

pub fn run() -> Result<()> {
    let daemon = unsafe { OwnedFd::from_raw_fd(3) };
    if unsafe { libc::fcntl(daemon.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let connection = Connection::connect_to_env().context("connect to the session compositor")?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let shm: WlShm = globals.bind(&qh, 1..=1, ())?;
    let output: WlOutput = globals.bind(&qh, 4..=4, ())?;
    let seat: WlSeat = globals.bind(&qh, 1..=7, ())?;
    let screencopy: ZwlrScreencopyManagerV1 = globals.bind(&qh, 3..=3, ())?;
    let pointers: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ())?;
    let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&qh, 1..=1, ())?;
    let copies: ExtImageCopyCaptureManagerV1 = globals.bind(&qh, 1..=1, ())?;

    let clipboard = clipboard::Session::open(&daemon)
        .inspect_err(|error| tracing::warn!(error = %format!("{error:#}"), "the clipboard is not shared"))
        .ok();
    let pointer = pointers.create_virtual_pointer(Some(&seat), &qh, ());
    let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
    let keymap = Keymap::load()?;
    keyboard.keymap(1, keymap.fd.as_fd(), keymap.size);

    let mut state = State {
        daemon,
        shm,
        output,
        output_name: None,
        _seat: seat,
        screencopy,
        sources,
        copies,
        pointer,
        keyboard,
        keymap,
        wl_pointer: None,
        cursor: None,
        size: (1280, 800),
        scale: 100,
        mode: None,
        attached: false,
        tuned: false,
        capture: Capture::default(),
        clipboard,
        sink: None,
        source: None,
        camera_device: std::env::var("YUOS_REMOTE_CAMERA").ok(),
        camera: None,
        running: true,
    };
    queue.roundtrip(&mut state)?;

    while state.running {
        state.pump(&qh);
        queue.flush()?;
        let guard = loop {
            match queue.prepare_read() {
                Some(guard) => break guard,
                None => {
                    queue.dispatch_pending(&mut state)?;
                }
            }
        };
        let mut fds = [
            libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: state.daemon.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: state.sink.as_ref().map_or(-1, sound::Sink::fd), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: state.source.as_ref().map_or(-1, microphone::Source::fd), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: state.camera.as_ref().map_or(-1, camera::Writer::fd), events: libc::POLLPRI, revents: 0 },
        ];
        let timeout = state.timeout().map_or(-1, |delay| delay.as_millis().min(1000) as i32);
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        }
        if fds[0].revents != 0 {
            if let Err(error) = guard.read() {
                if !matches!(&error, wayland_client::backend::WaylandError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock) {
                    return Err(error.into());
                }
            }
        } else {
            drop(guard);
        }
        queue.dispatch_pending(&mut state)?;
        if fds[1].revents != 0 {
            state.daemon_messages()?;
        }
        if fds[2].revents != 0 {
            state.play()?;
        }
        if fds[3].revents != 0 {
            state.listen()?;
        }
        if fds[4].revents != 0 {
            state.watch()?;
        }
        if let Some(source) = &mut state.source {
            source.pace();
        }
    }
    Ok(())
}

struct State {
    daemon: OwnedFd,
    shm: WlShm,
    output: WlOutput,
    output_name: Option<String>,
    _seat: WlSeat,
    screencopy: ZwlrScreencopyManagerV1,
    sources: ExtOutputImageCaptureSourceManagerV1,
    copies: ExtImageCopyCaptureManagerV1,
    pointer: ZwlrVirtualPointerV1,
    keyboard: ZwpVirtualKeyboardV1,
    keymap: Keymap,
    wl_pointer: Option<WlPointer>,
    cursor: Option<CursorCapture>,
    /// Output size requested by the RDP client.
    size: (u32, u32),
    /// The output scale in percent.
    scale: u32,
    /// Output mode last applied through the compositor IPC.
    mode: Option<(u32, u32, u32)>,
    attached: bool,
    tuned: bool,
    capture: Capture,
    clipboard: Option<clipboard::Session>,
    /// The session's "Remote Audio" output, while the client plays it.
    sink: Option<sound::Sink>,
    /// The session's "Remote Microphone", while the client can record.
    source: Option<microphone::Source>,
    /// The session's camera device, from the login worker.
    camera_device: Option<String>,
    /// Its writer, while the client has a camera.
    camera: Option<camera::Writer>,
    running: bool,
}

#[derive(Default)]
struct Capture {
    buffers: [Option<Shm>; 2],
    /// Held by the daemon until it acknowledges the frame.
    busy: [bool; 2],
    /// The daemon already has this buffer's descriptor.
    shared: [bool; 2],
    pending: Option<Pending>,
    /// The next frame must be complete instead of waiting for damage.
    full: bool,
    retry_at: Option<Instant>,
}

struct Pending {
    frame: ZwlrScreencopyFrameV1,
    spec: Option<(wl_shm::Format, u32, u32, u32)>,
    slot: Option<usize>,
    full: bool,
    y_invert: bool,
    damage: Vec<Rect>,
}

impl State {
    fn timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        [
            self.capture.retry_at,
            self.cursor.as_ref().and_then(|cursor| cursor.next_at),
            self.source.as_ref().and_then(microphone::Source::deadline),
        ]
            .into_iter()
            .flatten()
            .map(|at| at.saturating_duration_since(now))
            .min()
    }

    fn pump(&mut self, qh: &QueueHandle<State>) {
        let now = Instant::now();
        if self.capture.retry_at.is_some_and(|at| at <= now) {
            self.capture.retry_at = None;
        }
        if self.attached
            && self.capture.pending.is_none()
            && self.capture.retry_at.is_none()
            && self.capture.busy.contains(&false)
        {
            let frame = self.screencopy.capture_output(0, &self.output, qh, ());
            self.capture.pending = Some(Pending {
                frame,
                spec: None,
                slot: None,
                full: false,
                y_invert: false,
                damage: Vec::new(),
            });
        }
        if self.cursor.is_none() {
            if let Some(pointer) = &self.wl_pointer {
                let source = self.sources.create_source(&self.output, qh, ());
                let session = self.copies.create_pointer_cursor_session(&source, pointer, qh, ());
                let capture = session.get_capture_session(qh, ());
                self.cursor = Some(CursorCapture {
                    _source: source,
                    _session: session,
                    capture,
                    spec: None,
                    shm: None,
                    frame: None,
                    hotspot: (0, 0),
                    last: None,
                    next_at: None,
                });
            }
        }
        if let Some(cursor) = &mut self.cursor {
            if self.attached && cursor.frame.is_none() && cursor.next_at.is_none_or(|at| at <= now) {
                cursor.next_at = None;
                if let Some(shm) = &cursor.shm {
                    let frame = cursor.capture.create_frame(qh, ());
                    frame.attach_buffer(&shm.buffer);
                    frame.damage_buffer(0, 0, shm.width as i32, shm.height as i32);
                    frame.capture();
                    cursor.frame = Some(frame);
                }
            }
        }
    }

    fn abort_capture(&mut self) {
        if let Some(pending) = self.capture.pending.take() {
            pending.frame.destroy();
        }
    }

    fn daemon_messages(&mut self) -> Result<()> {
        loop {
            let (data, fd) = match proto::recv(self.daemon.as_raw_fd(), libc::MSG_DONTWAIT) {
                Ok(Some(message)) => message,
                Ok(None) => {
                    self.running = false;
                    return Ok(());
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            match ToBridge::decode(&data)? {
                ToBridge::Attach { width, height, scale } => {
                    self.size = (width, height);
                    self.scale = scale;
                    self.attached = true;
                    self.capture.full = true;
                    if !self.tuned {
                        self.tuned = true;
                        // Remote sessions skip effects that only add frames and render time.
                        if let Err(error) = hyprland(
                            "/eval hl.config({ animations = { enabled = false }, \
                             decoration = { blur = { enabled = false }, shadow = { enabled = false } } })",
                        ) {
                            tracing::warn!(error = %format!("{error:#}"), "could not tune the remote session");
                        }
                    }
                    if self.mode != Some((width, height, scale)) {
                        self.apply_mode();
                    }
                    self.abort_capture();
                    if let Some(cursor) = &mut self.cursor {
                        cursor.last = None;
                    }
                }
                ToBridge::Detach => {
                    self.attached = false;
                    self.abort_capture();
                    self.sink = None;
                    self.source = None;
                    self.camera = None;
                }
                ToBridge::Ack { buffer } => {
                    if let Some(busy) = self.capture.busy.get_mut(usize::from(buffer)) {
                        *busy = false;
                    }
                }
                ToBridge::Refresh => {
                    self.capture.full = true;
                    if self.capture.pending.as_ref().is_some_and(|pending| !pending.full) {
                        self.abort_capture();
                    }
                }
                ToBridge::Key { code, pressed } => self.key(code, pressed),
                ToBridge::Motion { x, y } => {
                    let (width, height) = self.size;
                    self.pointer.motion_absolute(now_ms(), x.min(width - 1), y.min(height - 1), width, height);
                    self.pointer.frame();
                }
                ToBridge::Button { code, pressed } => {
                    let state = if pressed { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released };
                    self.pointer.button(now_ms(), code, state);
                    self.pointer.frame();
                }
                ToBridge::Axis { horizontal, value120 } => {
                    let axis = if horizontal { wl_pointer::Axis::HorizontalScroll } else { wl_pointer::Axis::VerticalScroll };
                    let value = f64::from(value120) * 15.0 / 120.0;
                    self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
                    if value120 % 120 == 0 {
                        self.pointer.axis_discrete(now_ms(), axis, value, value120 / 120);
                    } else {
                        self.pointer.axis(now_ms(), axis, value);
                    }
                    self.pointer.frame();
                }
                ToBridge::AudioStart { rate, channels } => {
                    self.sink = None;
                    self.sink = sound::Sink::open(rate, channels)
                        .inspect_err(|error| tracing::warn!(error = %format!("{error:#}"), "no remote audio output"))
                        .ok();
                }
                ToBridge::AudioStop => self.sink = None,
                ToBridge::MicrophoneStart { rate, channels } => {
                    self.source = None;
                    self.source = microphone::Source::open(rate, channels)
                        .inspect_err(|error| tracing::warn!(error = %format!("{error:#}"), "no remote microphone"))
                        .ok();
                }
                ToBridge::MicrophoneStop => self.source = None,
                ToBridge::CameraStart => {
                    self.camera = None;
                    self.camera = self.camera_device.as_deref().and_then(|device| {
                        camera::Writer::open(device)
                            .inspect_err(|error| tracing::warn!(error = %format!("{error:#}"), "no remote camera"))
                            .ok()
                    });
                }
                ToBridge::CameraStop => self.camera = None,
                ToBridge::CameraFrame { format, width, height } => {
                    if let (Some(camera), Some(Ok(data))) = (&mut self.camera, fd.map(proto::read_blob)) {
                        camera.frame(format, width, height, &data);
                    }
                }
                ToBridge::MicrophoneData(pcm) => {
                    if let Some(source) = &mut self.source {
                        source.push(&pcm);
                    }
                }
                message @ (ToBridge::ClipboardReset
                | ToBridge::ClipboardAdvertise
                | ToBridge::ClipboardOffer(_)
                | ToBridge::ClipboardRender(_)
                | ToBridge::ClipboardData { .. }) => {
                    if let Some(clipboard) = &mut self.clipboard {
                        clipboard.handle(message, fd);
                    }
                }
            }
        }
    }

    /// Tell the daemon when an app starts or stops recording from the remote
    /// microphone.
    fn listen(&mut self) -> Result<()> {
        let Some(source) = &mut self.source else { return Ok(()) };
        match source.changed() {
            Ok(Some(true)) => self.send(&ToDaemon::Microphone(true), None),
            Ok(Some(false)) => {
                self.source = self.source.take().and_then(|source| source.reopen().ok());
                self.send(&ToDaemon::Microphone(false), None)
            }
            Ok(None) => Ok(()),
            Err(_) => {
                self.source = None;
                self.send(&ToDaemon::Microphone(false), None)
            }
        }
    }

    /// Tell the daemon when an app starts or stops capturing from the camera.
    fn watch(&mut self) -> Result<()> {
        match self.camera.as_mut().and_then(camera::Writer::changed) {
            Some(on) => self.send(&ToDaemon::Camera(on), None),
            None => Ok(()),
        }
    }

    /// Pass on what apps played into the remote audio output.
    fn play(&mut self) -> Result<()> {
        match self.sink.as_mut().and_then(sound::Sink::read) {
            Some(pcm) if pcm.is_empty() => Ok(()),
            Some(pcm) => self.send(&ToDaemon::Audio(pcm), None),
            None => {
                self.sink = None;
                Ok(())
            }
        }
    }

    fn apply_mode(&mut self) {
        let Some(name) = self.output_name.clone() else { return };
        let (width, height) = self.size;
        let scale = f64::from(self.scale) / 100.0;
        let command = format!(
            "/eval hl.monitor({{ output = \"{name}\", mode = \"{width}x{height}@{REFRESH_HZ}\", position = \"0x0\", scale = \"{scale}\" }})"
        );
        match hyprland(&command) {
            Ok(reply) if reply.trim() == "ok" => self.mode = Some((width, height, self.scale)),
            Ok(reply) => tracing::warn!(%reply, "the compositor refused the remote output mode"),
            Err(error) => tracing::warn!(error = %format!("{error:#}"), "could not set the remote output mode"),
        }
    }

    fn key(&mut self, code: u32, pressed: bool) {
        self.keyboard.key(now_ms(), code, u32::from(pressed));
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        let state = &mut self.keymap.state;
        state.update_key(xkb::Keycode::new(code + 8), direction);
        self.keyboard.modifiers(
            state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            state.serialize_mods(xkb::STATE_MODS_LATCHED),
            state.serialize_mods(xkb::STATE_MODS_LOCKED),
            state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        );
    }

    fn send(&self, message: &ToDaemon, fd: Option<std::os::fd::RawFd>) -> Result<()> {
        proto::send(self.daemon.as_raw_fd(), &message.encode(), fd).context("send to the remote desktop daemon")
    }
}

/// Copy the virtual output into a free buffer and hand it to the daemon.
impl Dispatch<ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let capture = &mut state.capture;
        let Some(pending) = capture.pending.as_mut().filter(|pending| &pending.frame == frame) else { return };
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer { format: WEnum::Value(format), width, height, stride }
                if matches!(format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888) =>
            {
                pending.spec = Some((format, width, height, stride));
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                let Some((format, width, height, stride)) = pending.spec else {
                    tracing::warn!("the compositor offered no usable shm frame format");
                    capture.retry_at = Some(Instant::now() + RETRY);
                    return state.abort_capture();
                };
                let Some(slot) = capture.busy.iter().position(|busy| !busy) else { return };
                let reusable = capture.buffers[slot]
                    .as_ref()
                    .is_some_and(|shm| (shm.format, shm.width, shm.height, shm.stride) == (format, width, height, stride));
                if !reusable {
                    match Shm::new(&state.shm, qh, format, width, height, stride) {
                        Ok(shm) => {
                            capture.buffers[slot] = Some(shm);
                            capture.shared[slot] = false;
                        }
                        Err(error) => {
                            tracing::warn!(error = %format!("{error:#}"), "frame buffer allocation failed");
                            capture.retry_at = Some(Instant::now() + RETRY);
                            return state.abort_capture();
                        }
                    }
                }
                let buffer = &capture.buffers[slot].as_ref().unwrap().buffer;
                pending.slot = Some(slot);
                pending.full = std::mem::take(&mut capture.full);
                if pending.full {
                    frame.copy(buffer);
                } else {
                    frame.copy_with_damage(buffer);
                }
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags: WEnum::Value(flags) } => {
                pending.y_invert = flags.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
            }
            zwlr_screencopy_frame_v1::Event::Damage { x, y, width, height } => {
                if let Some((_, frame_width, frame_height, _)) = pending.spec {
                    let x = x.min(frame_width);
                    let y = y.min(frame_height);
                    let rect = Rect { x, y, width: width.min(frame_width - x), height: height.min(frame_height - y) };
                    if rect.width > 0 && rect.height > 0 {
                        pending.damage.push(rect);
                    }
                }
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                let pending = capture.pending.take().unwrap();
                pending.frame.destroy();
                let (Some(slot), Some((_, width, height, stride))) = (pending.slot, pending.spec) else { return };
                let full = pending.full || pending.damage.is_empty() || pending.damage.len() > proto::MAX_DAMAGE;
                let message = ToDaemon::Frame(Frame {
                    buffer: slot as u8,
                    width,
                    height,
                    stride,
                    y_invert: pending.y_invert,
                    full,
                    damage: if full { Vec::new() } else { pending.damage },
                });
                let fd = (!capture.shared[slot]).then(|| capture.buffers[slot].as_ref().unwrap().fd.as_raw_fd());
                capture.busy[slot] = true;
                capture.shared[slot] = true;
                if let Err(error) = state.send(&message, fd) {
                    tracing::warn!(error = %format!("{error:#}"), "lost the remote desktop daemon");
                    state.running = false;
                }
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                capture.full = true;
                capture.retry_at = Some(Instant::now() + RETRY);
                state.abort_capture();
            }
            _ => {}
        }
    }
}

struct CursorCapture {
    _source: ExtImageCaptureSourceV1,
    _session: ExtImageCopyCaptureCursorSessionV1,
    capture: ExtImageCopyCaptureSessionV1,
    spec: Option<(u32, u32)>,
    shm: Option<Shm>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    hotspot: (u32, u32),
    last: Option<Cursor>,
    next_at: Option<Instant>,
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureCursorSessionV1,
        event: ext_image_copy_capture_cursor_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (Some(cursor), ext_image_copy_capture_cursor_session_v1::Event::Hotspot { x, y }) = (&mut state.cursor, event) {
            cursor.hotspot = (x.max(0) as u32, y.max(0) as u32);
            cursor.last = None;
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(cursor) = &mut state.cursor else { return };
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => cursor.spec = Some((width, height)),
            ext_image_copy_capture_session_v1::Event::Done => {
                let Some((width, height)) = cursor.spec else { return };
                if width == 0 || height == 0 || width > proto::MAX_CURSOR || height > proto::MAX_CURSOR {
                    cursor.shm = None;
                    return;
                }
                if cursor.shm.as_ref().is_some_and(|shm| (shm.width, shm.height) == (width, height)) {
                    return;
                }
                if let Some(frame) = cursor.frame.take() {
                    frame.destroy();
                }
                cursor.shm = Shm::new(&state.shm, qh, wl_shm::Format::Argb8888, width, height, width * 4)
                    .inspect_err(|error| tracing::warn!(error = %format!("{error:#}"), "cursor buffer allocation failed"))
                    .ok();
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                cursor.shm = None;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(cursor) = &mut state.cursor else { return };
        if cursor.frame.as_ref() != Some(frame) {
            return;
        }
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => {
                cursor.frame.take().unwrap().destroy();
                cursor.next_at = Some(Instant::now() + CURSOR_INTERVAL);
                let Some(shm) = &cursor.shm else { return };
                let Some(pixels) = shm.read() else { return };
                let image = Cursor {
                    width: shm.width,
                    height: shm.height,
                    hot_x: cursor.hotspot.0.min(shm.width - 1),
                    hot_y: cursor.hotspot.1.min(shm.height - 1),
                    pixels,
                };
                if cursor.last.as_ref() != Some(&image) {
                    let message = ToDaemon::Cursor(image.clone());
                    cursor.last = Some(image);
                    if let Err(error) = state.send(&message, None) {
                        tracing::warn!(error = %format!("{error:#}"), "lost the remote desktop daemon");
                        state.running = false;
                    }
                }
            }
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                cursor.frame.take().unwrap().destroy();
                cursor.next_at = Some(Instant::now() + RETRY);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(state: &mut Self, _: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            // Interpolated into a compositor IPC command.
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                state.output_name = Some(name);
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event {
            if capabilities.contains(wl_seat::Capability::Pointer) && state.wl_pointer.is_none() {
                state.wl_pointer = Some(seat.get_pointer(qh, ()));
            }
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlPointer);
delegate_noop!(State: ZwlrScreencopyManagerV1);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);

/// One shm buffer in a memfd sealed against shrinking, which the Root daemon
/// requires before it maps the buffer.
struct Shm {
    fd: OwnedFd,
    pool: WlShmPool,
    buffer: WlBuffer,
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

impl Shm {
    fn new(shm: &WlShm, qh: &QueueHandle<State>, format: wl_shm::Format, width: u32, height: u32, stride: u32) -> Result<Self> {
        let size = stride as usize * height as usize;
        let fd = memfd(size)?;
        let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(0, width as i32, height as i32, stride as i32, format, qh, ());
        Ok(Self { fd, pool, buffer, format, width, height, stride })
    }

    fn read(&self) -> Option<Vec<u8>> {
        let mut pixels = vec![0u8; self.stride as usize * self.height as usize];
        let read = unsafe { libc::pread(self.fd.as_raw_fd(), pixels.as_mut_ptr().cast(), pixels.len(), 0) };
        (read as usize == pixels.len()).then_some(pixels)
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

fn memfd(size: usize) -> Result<OwnedFd> {
    let fd = unsafe { libc::memfd_create(c"yuos-remote-desktop".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::ftruncate(fd.as_raw_fd(), size as libc::off_t) } != 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL) } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(fd)
}

/// The system keyboard layout, compiled once; the bridge tracks modifier
/// state itself because virtual keyboards report it explicitly.
struct Keymap {
    fd: OwnedFd,
    size: u32,
    state: xkb::State,
}

impl Keymap {
    fn load() -> Result<Self> {
        let defaults = std::fs::read_to_string("/etc/default/keyboard").unwrap_or_default();
        let value = |key: &str| {
            defaults
                .lines()
                .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))
                .map(|value| value.trim().trim_matches('"').to_owned())
                .unwrap_or_default()
        };
        let layout = Some(value("XKBLAYOUT")).filter(|layout| !layout.is_empty()).unwrap_or_else(|| "us".into());
        let model = Some(value("XKBMODEL")).filter(|model| !model.is_empty()).unwrap_or_else(|| "pc105".into());
        let options = Some(value("XKBOPTIONS")).filter(|options| !options.is_empty());
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(&context, "evdev", &model, &layout, &value("XKBVARIANT"), options, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .ok_or_else(|| anyhow!("cannot compile keyboard layout {layout}"))?;
        let mut text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1).into_bytes();
        text.push(0);
        let fd = memfd(text.len())?;
        if unsafe { libc::pwrite(fd.as_raw_fd(), text.as_ptr().cast(), text.len(), 0) } as usize != text.len() {
            return Err(anyhow!("write keymap"));
        }
        Ok(Self { fd, size: text.len() as u32, state: xkb::State::new(&keymap) })
    }
}

fn now_ms() -> u32 {
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    (time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000) as u32
}

/// One request to this session's compositor IPC socket.
fn hyprland(command: &str) -> Result<String> {
    let runtime = PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?);
    let display = std::env::var("WAYLAND_DISPLAY")?;
    let socket = std::fs::read_dir(runtime.join("hypr"))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|dir| {
            std::fs::read_to_string(dir.join("hyprland.lock"))
                .is_ok_and(|lock| lock.lines().nth(1) == Some(display.as_str()))
        })
        .context("compositor IPC socket")?
        .join(".socket.sock");
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(command.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}
