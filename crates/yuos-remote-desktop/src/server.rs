//! Root RDP daemon. Each TCP connection runs its own IronRDP server. The
//! credential validator signs the user in (or re-checks the password for an
//! existing remote session); the binder then attaches the connection to that
//! user's in-session bridge. Disconnecting keeps the session; logging out of
//! the desktop ends it.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::io::Write;
use std::net::SocketAddr;
use std::num::{NonZeroU16, NonZeroUsize};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use bytes::Bytes;
use ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp_server::{
    BitmapUpdate, BoundConnection, ConnectionBinder, ConnectionHandler, ConnectionInfo, ConnectionPolicy, CredentialDecision,
    CredentialValidationError, CredentialValidator, Credentials, DesktopSize, DisplayContext,
    DisplayUpdate, KeyboardEvent, MouseEvent, PixelFormat, RdpServer, RdpServerDisplay,
    RdpServerDisplayUpdates, RdpServerInputHandler, ServerError, ServerErrorExt, ServerEvent, ServerResult,
    TlsIdentityCtx,
};
use ironrdp_rdpsnd::pdu::AudioFormat;
use tokio::io::unix::AsyncFd;
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedSender;
use tokio_rustls::TlsAcceptor;

use crate::gfx::{self, Pipeline};
use crate::proto::{self, Cursor, Frame, Rect, ToBridge, ToDaemon};
use crate::seat::{self, RemoteSeat};
use crate::{camera, clipboard, config, input, location, microphone, pam, sound, tls};

const SELF: &str = "/usr/lib/yuos/bin/yuos-remote-desktop";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(60);
const RESIZE_GRACE: Duration = Duration::from_secs(3);
const MAX_SIZE: DesktopSize = DesktopSize { width: 4096, height: 2160 };

pub fn run() -> Result<()> {
    let listen = config::listen()?;
    seat::load_driver()?;
    let (cert, key) = tls::ensure()?;
    let tls = TlsIdentityCtx::init_from_paths(&cert, &key)
        .and_then(|identity| identity.make_acceptor())
        .map_err(|error| anyhow!("TLS identity: {error}"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let sessions = Arc::new(Sessions::default());
    let result = runtime.block_on(serve(listen, tls, sessions.clone()));
    sessions.end_all();
    result
}

async fn serve(listen: SocketAddr, tls: TlsAcceptor, sessions: Arc<Sessions>) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let listener = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("listen on {listen}"))?;
    tracing::info!(%listen, "remote desktop listening");
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        tracing::warn!(%error, "accept failed");
                        continue;
                    }
                };
                let _ = stream.set_nodelay(true);
                let stream = stream.into_std()?;
                let (tls, sessions, main) = (tls.clone(), sessions.clone(), Handle::current());
                std::thread::Builder::new()
                    .name("rdp-connection".into())
                    .spawn(move || connection(stream, peer, tls, sessions, main))?;
            }
            _ = terminate.recv() => return Ok(()),
            _ = interrupt.recv() => return Ok(()),
        }
    }
}

/// IronRDP connection futures are not `Send`; each runs on its own thread.
fn connection(stream: std::net::TcpStream, peer: SocketAddr, tls: TlsAcceptor, sessions: Arc<Sessions>, main: Handle) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return tracing::error!(%error, "connection runtime"),
    };
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async move {
        let stream = match tokio::net::TcpStream::from_std(stream) {
            Ok(stream) => stream,
            Err(error) => return tracing::warn!(%peer, %error, "connection setup"),
        };
        let pipeline = Pipeline::new();
        let scale = Arc::new(AtomicU32::new(100));
        let bound = Arc::new(Bound::default());
        let binder = Binder { sessions: sessions.clone(), pipeline: pipeline.clone(), scale: scale.clone(), bound: bound.clone() };
        let mut server = RdpServer::builder()
            .with_addr(peer)
            .with_tls(tls)
            .with_input_handler(NoInput)
            .with_display_handler(Pending)
            .with_credential_validator(Some(Arc::new(Validator { sessions, peer, main })))
            .with_connection_binder(Some(Arc::new(binder)))
            .with_connection_handler(Some(Box::new(Scale(scale))))
            .with_connection_policy(ConnectionPolicy::Reject)
            // Start at the client's size instead of resizing after activation.
            .with_honor_client_desktop_size(Some(MAX_SIZE))
            .with_gfx_factory(Some(Box::new(gfx::Factory(pipeline))))
            .with_cliprdr_factory(Some(Box::new(clipboard::Factory(bound.clone()))))
            .with_sound_factory(Some(Box::new(sound::Factory(bound.clone()))))
            .with_rdpeai_factory(Some(Box::new(microphone::Factory(bound.clone()))))
            .with_dynamic_channel_factory(Box::new(location::Factory))
            .with_dynamic_channel_factory(Box::new(camera::Factory(bound.clone())))
            .build();
        let _ = bound.events.set(server.event_sender().clone());
        match server.run_connection(stream).await {
            Ok(()) => tracing::info!(%peer, "remote desktop client disconnected"),
            Err(error) => tracing::info!(%peer, %error, "remote desktop connection ended"),
        }
    });
}

#[derive(Default)]
struct Sessions {
    map: Mutex<HashMap<String, Arc<Session>>>,
    starting: tokio::sync::Mutex<()>,
}

impl Sessions {
    fn get(&self, name: &str) -> Option<Arc<Session>> {
        self.map.lock().unwrap().get(name).cloned()
    }

    async fn sign_in(self: Arc<Self>, user: String, password: String, rhost: String) -> Result<bool> {
        let Some(name) = canonical(&user) else { return Ok(false) };
        let _starting = self.starting.lock().await;
        if self.get(&name).is_some() {
            let verified = tokio::task::spawn_blocking(move || pam::verify("yuos-desktop", &user, &password)).await?;
            return Ok(verified.is_ok_and(|account| account == name));
        }
        let started = tokio::task::spawn_blocking({
            let name = name.clone();
            move || Session::start(&name, &user, &password, &rhost)
        })
        .await??;
        let Some(session) = started else { return Ok(false) };
        let session = Arc::new(session);
        self.map.lock().unwrap().insert(name.clone(), session.clone());
        tokio::spawn(watch(self.clone(), name, session));
        Ok(true)
    }

    fn end_all(&self) {
        let sessions: Vec<_> = self.map.lock().unwrap().drain().map(|(_, session)| session).collect();
        for session in &sessions {
            session.close();
        }
        for session in sessions {
            session.end();
        }
    }
}

/// Runs until the user logs out or the bridge goes away, then ends the login.
async fn watch(sessions: Arc<Sessions>, name: String, session: Arc<Session>) {
    tokio::select! {
        _ = session.control.readable() => {}
        _ = read_frames(session.link.clone()) => {}
    }
    tracing::info!(user = %name, "remote desktop session ended");
    sessions.map.lock().unwrap().remove(&name);
    let _ = tokio::task::spawn_blocking(move || session.end()).await;
}

struct Session {
    control: AsyncFd<OwnedFd>,
    worker: Mutex<Option<Child>>,
    seat: Mutex<Option<RemoteSeat>>,
    link: Arc<Link>,
}

impl Session {
    /// Create the seat and let the Root worker sign the user in. `None` means
    /// PAM refused the credentials.
    fn start(name: &str, user: &str, password: &str, rhost: &str) -> Result<Option<Self>> {
        let uid = uid(name)?;
        let seat = RemoteSeat::create(uid)?;
        let (control, worker_end) = proto::seqpacket_pair()?;
        let mut worker = spawn_worker(&worker_end)?;
        drop(worker_end);
        let mut request = Vec::new();
        for field in [user, password, rhost, &seat.seat()] {
            request.extend_from_slice(field.as_bytes());
            request.push(0);
        }
        let written = worker.stdin.take().context("worker stdin")?.write_all(&request);
        request.iter_mut().for_each(|byte| unsafe { std::ptr::write_volatile(byte, 0) });
        written?;

        let mut poll = libc::pollfd { fd: control.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ready = unsafe { libc::poll(&mut poll, 1, SIGN_IN_TIMEOUT.as_millis() as i32) };
        let reply = if ready > 0 { proto::recv(control.as_raw_fd(), libc::MSG_DONTWAIT)? } else { None };
        match reply {
            Some((data, Some(bridge))) if data.len() == 5 && data[0] == 1 && data[1..] == uid.to_le_bytes() => {
                Ok(Some(Self {
                    control: AsyncFd::new(control)?,
                    worker: Mutex::new(Some(worker)),
                    seat: Mutex::new(Some(seat)),
                    link: Arc::new(Link::new(bridge)?),
                }))
            }
            Some((data, _)) if data.first() == Some(&0) => {
                tracing::info!(user = %name, reason = %String::from_utf8_lossy(&data[1..]), "remote sign-in refused");
                let _ = worker.wait();
                Ok(None)
            }
            _ => {
                let _ = worker.kill();
                let _ = worker.wait();
                Err(anyhow!("the remote login worker did not answer"))
            }
        }
    }

    /// Ask the worker to log the user out.
    fn close(&self) {
        unsafe { libc::shutdown(self.control.as_raw_fd(), libc::SHUT_RDWR) };
    }

    fn end(&self) {
        self.close();
        if let Some(mut worker) = self.worker.lock().unwrap().take() {
            let deadline = Instant::now() + Duration::from_secs(20);
            while matches!(worker.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            if matches!(worker.try_wait(), Ok(None)) {
                let _ = worker.kill();
                let _ = worker.wait();
            }
        }
        self.seat.lock().unwrap().take();
    }
}

fn spawn_worker(control: &OwnedFd) -> Result<Child> {
    let fd = control.as_raw_fd();
    let mut command = Command::new(SELF);
    command.arg("session").stdin(Stdio::piped());
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(fd, 3) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().context("start the remote login worker")
}

/// Domain prefixes typed into Windows clients (`.\user`, `HOST\user`) name
/// this computer's account.
fn account_name(username: &str) -> &str {
    username.rsplit('\\').next().unwrap_or(username).trim()
}

fn canonical(user: &str) -> Option<String> {
    passwd(user).map(|(name, _)| name)
}

fn uid(name: &str) -> Result<u32> {
    passwd(name).map(|(_, uid)| uid).ok_or_else(|| anyhow!("unknown account {name}"))
}

fn passwd(name: &str) -> Option<(String, u32)> {
    let cname = CString::new(name).ok()?;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut found = std::ptr::null_mut();
    let status = unsafe { libc::getpwnam_r(cname.as_ptr(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() || entry.pw_uid == 0 {
        return None;
    }
    Some((unsafe { CStr::from_ptr(entry.pw_name) }.to_str().ok()?.to_owned(), entry.pw_uid))
}

/// Never larger than the client asked for: sides are even for H.264, so an
/// odd side rounds down.
fn clamp(width: u32, height: u32) -> DesktopSize {
    let width = width.clamp(200, u32::from(MAX_SIZE.width)) & !1;
    let height = height.clamp(200, u32::from(MAX_SIZE.height)) & !1;
    DesktopSize { width: width as u16, height: height as u16 }
}

struct Validator {
    sessions: Arc<Sessions>,
    peer: SocketAddr,
    main: Handle,
}

#[async_trait::async_trait]
impl CredentialValidator for Validator {
    async fn validate(&self, credentials: &Credentials) -> Result<CredentialDecision, CredentialValidationError> {
        let user = account_name(&credentials.username).to_owned();
        let password = credentials.password.clone();
        if user.is_empty()
            || user.len() > 256
            || user.contains(['\0', '/', ':'])
            || password.is_empty()
            || password.len() > 4096
        {
            return Ok(CredentialDecision::Reject);
        }
        let task = self.main.spawn(self.sessions.clone().sign_in(user, password, self.peer.ip().to_string()));
        match task.await {
            Ok(Ok(true)) => Ok(CredentialDecision::Accept),
            Ok(Ok(false)) => Ok(CredentialDecision::Reject),
            Ok(Err(error)) => {
                tracing::warn!(peer = %self.peer, error = %format!("{error:#}"), "remote sign-in failed");
                Ok(CredentialDecision::Reject)
            }
            Err(error) => Err(CredentialValidationError::new(error)),
        }
    }
}

struct Binder {
    sessions: Arc<Sessions>,
    pipeline: Arc<Pipeline>,
    scale: Arc<AtomicU32>,
    bound: Arc<Bound>,
}

/// What a connection's channels share with the session the binder attaches
/// it to: the session's bridge, and the connection's server event queue.
#[derive(Default)]
pub struct Bound {
    pub link: OnceLock<Arc<Link>>,
    pub events: OnceLock<UnboundedSender<ServerEvent>>,
}

/// The client's desktop scale factor, from its connection request.
struct Scale(Arc<AtomicU32>);

impl ConnectionHandler for Scale {
    fn on_connection_info(&mut self, info: &ConnectionInfo) {
        if let Some(scale) = info.desktop_scale_factor {
            self.0.store(scale_percent(scale), Ordering::Relaxed);
        }
    }
}

fn scale_percent(scale: u32) -> u32 {
    scale.clamp(100, 300)
}

#[async_trait::async_trait]
impl ConnectionBinder for Binder {
    async fn bind_connection(&self, credentials: &Credentials, size: DesktopSize) -> ServerResult<BoundConnection> {
        let session = canonical(account_name(&credentials.username))
            .and_then(|name| self.sessions.get(&name))
            .ok_or_else(|| ServerError::reason("bind", "the remote session is not running"))?;
        session.link.request(size);
        let _ = self.bound.link.set(session.link.clone());
        {
            let mut state = session.link.state.lock().unwrap();
            state.events = self.bound.events.get().cloned();
            state.microphone = None;
            state.camera = None;
        }
        session.link.send(ToBridge::ClipboardReset);
        session.link.send(ToBridge::MicrophoneStop);
        session.link.send(ToBridge::CameraStop);
        Ok(BoundConnection {
            display: Box::new(RemoteDisplay {
                link: session.link.clone(),
                pipeline: self.pipeline.clone(),
                scale: self.scale.clone(),
            }),
            input: Box::new(RemoteInput { link: session.link.clone() }),
        })
    }
}

/// Stands in until the binder attaches the signed-in user's display.
struct Pending;

#[async_trait::async_trait]
impl RdpServerDisplay for Pending {
    async fn size(&mut self) -> DesktopSize {
        DesktopSize { width: 1280, height: 800 }
    }

    /// The negotiated size exactly: IronRDP drops a client whose desktop
    /// differs from what it negotiated.
    async fn request_initial_size(&mut self, client_size: DesktopSize) -> DesktopSize {
        DesktopSize {
            width: client_size.width.clamp(200, MAX_SIZE.width),
            height: client_size.height.clamp(200, MAX_SIZE.height),
        }
    }

    async fn updates(&mut self, _ctx: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Err(ServerError::reason("display", "not signed in"))
    }
}

struct NoInput;

impl RdpServerInputHandler for NoInput {
    fn keyboard(&mut self, _event: KeyboardEvent) {}
    fn mouse(&mut self, _event: MouseEvent) {}
}

/// The daemon's end of one session's bridge. The bridge captures into two
/// buffers; the daemon holds only the newest unsent frame plus the union of
/// damage since the encoder last pulled, so a slow link drops stale frames
/// instead of queueing them.
pub struct Link {
    fd: AsyncFd<OwnedFd>,
    state: Mutex<LinkState>,
    changed: tokio::sync::Notify,
}

struct LinkState {
    /// The size the RDP connection currently has.
    size: DesktopSize,
    /// The output scale in percent.
    scale: u32,
    /// A requested output size and how long to wait for the compositor.
    target: Option<(DesktopSize, Instant)>,
    resize: bool,
    buffers: [Option<Arc<Mapping>>; 2],
    latest: Option<Frame>,
    damage: Vec<Rect>,
    full: bool,
    cursor: Option<Cursor>,
    /// The connection currently pulling updates; 0 when none is attached.
    subscriber: u64,
    next_subscriber: u64,
    /// The newest bound connection's server, for what the bridge sends it.
    events: Option<UnboundedSender<ServerEvent>>,
    /// The session's sound, while a connection (identified by its `Bound`)
    /// plays it.
    audio: Option<(usize, sound::Output)>,
    /// The format the client records in, once it can, and the recording while
    /// an app in the session records.
    microphone: Option<(AudioFormat, Option<Arc<microphone::Recording>>)>,
    /// The client's camera, once it announced one.
    camera: Option<camera::Camera>,
}

impl LinkState {
    /// Whether `bound` is the newest connection.
    fn current(&self, bound: &Bound) -> bool {
        self.events.as_ref().zip(bound.events.get()).is_some_and(|(a, b)| a.same_channel(b))
    }
}

impl Link {
    fn new(fd: OwnedFd) -> Result<Self> {
        Ok(Self {
            fd: AsyncFd::new(fd)?,
            state: Mutex::new(LinkState {
                size: DesktopSize { width: 1280, height: 800 },
                scale: 100,
                target: None,
                resize: false,
                buffers: [None, None],
                latest: None,
                damage: Vec::new(),
                full: true,
                cursor: None,
                subscriber: 0,
                next_subscriber: 1,
                events: None,
                audio: None,
                microphone: None,
                camera: None,
            }),
            changed: tokio::sync::Notify::new(),
        })
    }

    fn send(&self, message: ToBridge) {
        self.send_with(message, None);
    }

    /// Start or stop playing the session's sound to `owner`'s client. A
    /// connection that was replaced cannot stop its successor's sound.
    pub fn set_audio(&self, owner: &Arc<Bound>, audio: Option<sound::Output>) {
        let owner = Arc::as_ptr(owner) as usize;
        let message = {
            let mut state = self.state.lock().unwrap();
            match audio {
                Some(output) => {
                    let message = ToBridge::AudioStart { rate: output.rate, channels: output.channels };
                    state.audio = Some((owner, output));
                    message
                }
                None if state.audio.as_ref().is_some_and(|(current, _)| *current == owner) => {
                    state.audio = None;
                    ToBridge::AudioStop
                }
                None => return,
            }
        };
        self.send(message);
    }

    /// The client of `bound` can record; ignored once a newer connection took
    /// over.
    pub fn microphone_available(&self, bound: &Bound, format: AudioFormat) {
        {
            let mut state = self.state.lock().unwrap();
            if !state.current(bound) {
                return;
            }
            state.microphone = Some((format.clone(), None));
        }
        self.send(ToBridge::MicrophoneStart { rate: format.n_samples_per_sec, channels: u32::from(format.n_channels) });
    }

    fn record(self: &Arc<Self>, on: bool) {
        let mut state = self.state.lock().unwrap();
        let state = &mut *state;
        let (Some((format, recording)), Some(events)) = (state.microphone.as_mut(), state.events.as_ref()) else {
            return;
        };
        match (on, recording.take()) {
            (true, None) => *recording = Some(microphone::Recording::start(self.clone(), events.clone(), format.clone())),
            (true, current) => *recording = current,
            (false, Some(current)) => current.stop(events),
            (false, None) => {}
        }
    }

    /// The client of `bound` announced a camera; the session uses the first.
    pub fn camera_added(&self, bound: &Bound, camera: camera::Camera) {
        {
            let mut state = self.state.lock().unwrap();
            if !state.current(bound) || state.camera.is_some() {
                return;
            }
            state.camera = Some(camera);
        }
        self.send(ToBridge::CameraStart);
    }

    pub fn camera_removed(&self, channel_name: &str) {
        {
            let mut state = self.state.lock().unwrap();
            let state = &mut *state;
            if !state.camera.as_ref().is_some_and(|camera| camera.device.channel_name == channel_name) {
                return;
            }
            let capture = state.camera.take().and_then(|camera| camera.capture);
            if let (Some(capture), Some(events)) = (capture, state.events.as_ref()) {
                capture.stop(events);
            }
        }
        self.send(ToBridge::CameraStop);
    }

    fn capture(self: &Arc<Self>, on: bool) {
        let mut state = self.state.lock().unwrap();
        let state = &mut *state;
        let (Some(camera), Some(events)) = (state.camera.as_mut(), state.events.as_ref()) else {
            return;
        };
        match (on, camera.capture.take()) {
            (true, None) => {
                let capture = camera::Capture::start(self.clone(), events.clone(), camera);
                camera.capture = Some(capture);
            }
            (true, current) => camera.capture = current,
            (false, Some(current)) => current.stop(events),
            (false, None) => {}
        }
    }

    pub fn camera_frame(&self, media_type: &ironrdp_rdpecam::pdu::MediaType, data: &[u8]) {
        if let Ok(blob) = proto::blob(data) {
            let message =
                ToBridge::CameraFrame { format: media_type.format as u8, width: media_type.width, height: media_type.height };
            self.send_with(message, Some(blob));
        }
    }

    pub fn send_with(&self, message: ToBridge, fd: Option<OwnedFd>) {
        if let Err(error) = proto::send(self.fd.as_raw_fd(), &message.encode(), fd.as_ref().map(|fd| fd.as_raw_fd())) {
            tracing::debug!(%error, "bridge message dropped");
        }
    }

    /// `size` is the negotiated desktop size. The output gets it rounded to
    /// even sides; frames at that size then resize the client to match.
    fn request(&self, size: DesktopSize) {
        let output = clamp(u32::from(size.width), u32::from(size.height));
        let scale = {
            let mut state = self.state.lock().unwrap();
            state.size = size;
            state.target = Some((output, Instant::now() + RESIZE_GRACE));
            state.scale
        };
        self.send(ToBridge::Attach { width: u32::from(output.width), height: u32::from(output.height), scale });
    }

    /// A newer connection replaces the previous one, whose stream then ends.
    fn subscribe(&self, scale: u32) -> u64 {
        let (generation, size) = {
            let mut state = self.state.lock().unwrap();
            state.subscriber = state.next_subscriber;
            state.next_subscriber += 1;
            state.full = true;
            state.scale = scale;
            (state.subscriber, clamp(u32::from(state.size.width), u32::from(state.size.height)))
        };
        self.changed.notify_one();
        self.send(ToBridge::Attach { width: u32::from(size.width), height: u32::from(size.height), scale });
        generation
    }

    fn unsubscribe(&self, generation: u64) {
        let released = {
            let mut state = self.state.lock().unwrap();
            if state.subscriber != generation {
                return;
            }
            state.subscriber = 0;
            state.latest.take().map(|frame| frame.buffer)
        };
        if let Some(buffer) = released {
            self.send(ToBridge::Ack { buffer });
        }
        self.send(ToBridge::Detach);
    }

    fn receive(self: &Arc<Self>, data: &[u8], fd: Option<OwnedFd>) -> Result<()> {
        let mut released = Vec::new();
        match ToDaemon::decode(data)? {
            ToDaemon::Cursor(cursor) => self.state.lock().unwrap().cursor = Some(cursor),
            ToDaemon::Frame(frame) => {
                let mut state = self.state.lock().unwrap();
                let index = usize::from(frame.buffer);
                if let Some(fd) = fd {
                    state.buffers[index] = Some(Arc::new(Mapping::new(fd)?));
                }
                let needed = frame.stride as usize * frame.height as usize;
                if !state.buffers[index].as_ref().is_some_and(|mapping| mapping.len >= needed) {
                    return Err(anyhow!("frame buffer is missing or too small"));
                }
                let size = DesktopSize { width: frame.width as u16, height: frame.height as u16 };
                let accept = match state.target {
                    Some((target, _)) if target == size => true,
                    Some((_, deadline)) => Instant::now() >= deadline,
                    None => true,
                };
                if !accept || state.subscriber == 0 {
                    released.push(frame.buffer);
                } else {
                    state.target = None;
                    if size != state.size {
                        state.size = size;
                        state.resize = true;
                        state.full = true;
                    }
                    if frame.full || state.full || state.damage.len() + frame.damage.len() > proto::MAX_DAMAGE {
                        state.full = true;
                        state.damage.clear();
                    } else {
                        state.damage.extend_from_slice(&frame.damage);
                    }
                    if let Some(older) = state.latest.replace(frame) {
                        released.push(older.buffer);
                    }
                }
            }
            ToDaemon::Microphone(on) => self.record(on),
            ToDaemon::Camera(on) => self.capture(on),
            ToDaemon::Audio(pcm) => {
                let mut state = self.state.lock().unwrap();
                let state = &mut *state;
                if let (Some((_, output)), Some(events)) = (state.audio.as_mut(), state.events.as_ref()) {
                    for wave in output.push(&pcm) {
                        let _ = events.send(ServerEvent::Rdpsnd(wave));
                    }
                }
            }
            message => {
                if let Some(message) = clipboard::from_bridge(message, fd) {
                    if let Some(events) = &self.state.lock().unwrap().events {
                        let _ = events.send(ServerEvent::Clipboard(message));
                    }
                }
            }
        }
        for buffer in released {
            self.send(ToBridge::Ack { buffer });
        }
        self.changed.notify_one();
        Ok(())
    }

    /// The next update for subscriber `generation`; `None` once replaced.
    fn take(&self, generation: u64, queue: &mut std::collections::VecDeque<DisplayUpdate>) -> Option<Option<DisplayUpdate>> {
        let mut state = self.state.lock().unwrap();
        if state.subscriber != generation {
            return Some(None);
        }
        if let Some(cursor) = state.cursor.take() {
            return Some(Some(pointer(cursor)));
        }
        if state.resize {
            state.resize = false;
            queue.clear();
            return Some(Some(DisplayUpdate::Resize(state.size)));
        }
        if let Some(update) = queue.pop_front() {
            return Some(Some(update));
        }
        let frame = state.latest.take()?;
        let whole = [Rect { x: 0, y: 0, width: frame.width, height: frame.height }];
        let full = std::mem::take(&mut state.full);
        let damage = std::mem::take(&mut state.damage);
        let rects = if full { &whole[..] } else { &damage[..] };
        if let Some(mapping) = state.buffers[usize::from(frame.buffer)].as_ref() {
            queue.extend(rects.iter().filter_map(|rect| bitmap(mapping, &frame, rect)).map(DisplayUpdate::Bitmap));
        }
        drop(state);
        self.send(ToBridge::Ack { buffer: frame.buffer });
        queue.pop_front().map(Some)
    }
}

impl Link {
    /// The pointer, then (when the client has room) the newest frame, for a
    /// connection that draws through the graphics pipeline.
    fn take_graphics(&self, generation: u64, room: bool) -> Option<Graphics> {
        let mut state = self.state.lock().unwrap();
        if state.subscriber != generation {
            return Some(Graphics::Replaced);
        }
        if let Some(cursor) = state.cursor.take() {
            return Some(Graphics::Pointer(pointer(cursor)));
        }
        if !room {
            return None;
        }
        let frame = state.latest.take()?;
        state.resize = false;
        let damage = std::mem::take(&mut state.damage);
        let damage = (!std::mem::take(&mut state.full)).then_some(damage);
        let mapping = state.buffers[usize::from(frame.buffer)].clone()?;
        Some(Graphics::Frame(frame, mapping, damage))
    }
}

enum Graphics {
    Replaced,
    Pointer(DisplayUpdate),
    /// A frame and what changed since the previous one (`None`: everything).
    Frame(Frame, Arc<Mapping>, Option<Vec<Rect>>),
}

async fn read_frames(link: Arc<Link>) {
    loop {
        let mut guard = match link.fd.readable().await {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let received = match guard.try_io(|fd| proto::recv(fd.as_raw_fd(), libc::MSG_DONTWAIT)) {
            Ok(received) => received,
            Err(_would_block) => continue,
        };
        match received {
            Ok(Some((data, fd))) => {
                if let Err(error) = link.receive(&data, fd) {
                    tracing::warn!(error = %format!("{error:#}"), "invalid message from bridge");
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "bridge connection failed");
                return;
            }
        }
    }
}

/// RDP pointer bitmaps are bottom-up with straight alpha; the compositor's
/// are top-down and premultiplied.
fn pointer(cursor: Cursor) -> DisplayUpdate {
    let row = cursor.width as usize * 4;
    let mut data: Vec<u8> = cursor.pixels.chunks_exact(row).rev().flatten().copied().collect();
    for pixel in data.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    DisplayUpdate::RGBAPointer(ironrdp_server::RGBAPointer {
        cache_index: 0,
        width: cursor.width as u16,
        height: cursor.height as u16,
        hot_x: cursor.hot_x as u16,
        hot_y: cursor.hot_y as u16,
        data,
    })
}

fn bitmap(mapping: &Mapping, frame: &Frame, rect: &Rect) -> Option<BitmapUpdate> {
    let (width, height) = (rect.width as usize, rect.height as usize);
    let pixels = mapping.bytes();
    let mut data = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let y = rect.y as usize + row;
        let source = if frame.y_invert { frame.height as usize - 1 - y } else { y };
        let start = source * frame.stride as usize + rect.x as usize * 4;
        data.extend_from_slice(pixels.get(start..start + width * 4)?);
    }
    Some(BitmapUpdate {
        x: rect.x as u16,
        y: rect.y as u16,
        width: NonZeroU16::new(rect.width as u16)?,
        height: NonZeroU16::new(rect.height as u16)?,
        format: PixelFormat::BgrX32,
        data: Bytes::from(data),
        stride: NonZeroUsize::new(width * 4)?,
    })
}

/// Read-only view of a bridge frame memfd. It must be sealed against
/// shrinking so the user's process cannot fault the Root daemon.
struct Mapping {
    address: *mut libc::c_void,
    len: usize,
    _fd: OwnedFd,
}

unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn new(fd: OwnedFd) -> Result<Self> {
        let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
        if seals < 0 || seals & libc::F_SEAL_SHRINK == 0 {
            return Err(anyhow!("frame buffer is not sealed against shrinking"));
        }
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) } != 0 || stat.st_size <= 0 {
            return Err(anyhow!("frame buffer size"));
        }
        let len = stat.st_size as usize;
        let address = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if address == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self { address, len, _fd: fd })
    }

    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.address.cast(), self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.address, self.len) };
    }
}

struct RemoteDisplay {
    link: Arc<Link>,
    pipeline: Arc<Pipeline>,
    scale: Arc<AtomicU32>,
}

#[async_trait::async_trait]
impl RdpServerDisplay for RemoteDisplay {
    async fn size(&mut self) -> DesktopSize {
        self.link.state.lock().unwrap().size
    }

    async fn request_initial_size(&mut self, _client_size: DesktopSize) -> DesktopSize {
        self.size().await
    }

    async fn updates(&mut self, ctx: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        let generation = self.link.subscribe(self.scale.load(Ordering::Relaxed));
        Ok(Box::new(Updates {
            link: self.link.clone(),
            generation,
            queue: Default::default(),
            output: ctx.gfx_handle.map(|handle| gfx::Output::new(handle, self.pipeline.clone())),
            pipeline: self.pipeline.clone(),
            since: Instant::now(),
            drawing: false,
        }))
    }

    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        if let Some(primary) = layout.monitors().iter().find(|monitor| monitor.is_primary()) {
            let (width, height) = primary.dimensions();
            let size = clamp(width, height);
            let scale = {
                let mut state = self.link.state.lock().unwrap();
                state.target = Some((size, Instant::now() + RESIZE_GRACE));
                if let Some(scale) = primary.desktop_scale_factor() {
                    state.scale = scale_percent(scale);
                }
                state.scale
            };
            self.link.send(ToBridge::Attach { width: u32::from(size.width), height: u32::from(size.height), scale });
        }
    }

    fn request_redraw(&mut self, _area: ironrdp_pdu::geometry::InclusiveRectangle) {
        self.link.state.lock().unwrap().full = true;
        self.link.send(ToBridge::Refresh);
    }
}

struct Updates {
    link: Arc<Link>,
    generation: u64,
    queue: std::collections::VecDeque<DisplayUpdate>,
    /// H.264 output while the client offers the graphics pipeline.
    output: Option<gfx::Output>,
    pipeline: Arc<Pipeline>,
    since: Instant,
    /// Frames currently go through the graphics pipeline.
    drawing: bool,
}

impl Updates {
    fn graphics(&mut self, room: bool) -> ServerResult<Option<Option<DisplayUpdate>>> {
        let Some(output) = self.output.as_mut() else { return Ok(None) };
        let (frame, mapping, damage) = match self.link.take_graphics(self.generation, room) {
            None => return Ok(None),
            Some(Graphics::Replaced) => return Ok(Some(None)),
            Some(Graphics::Pointer(update)) => return Ok(Some(Some(update))),
            Some(Graphics::Frame(frame, mapping, damage)) => (frame, mapping, damage),
        };
        let image = gfx::Image {
            pixels: mapping.bytes(),
            width: frame.width as u16,
            height: frame.height as u16,
            stride: frame.stride as usize,
            y_invert: frame.y_invert,
        };
        let sent = output.send(&image, damage.as_deref());
        self.link.send(ToBridge::Ack { buffer: frame.buffer });
        match sent {
            Ok(Some((width, height))) => Ok(Some(Some(DisplayUpdate::GraphicsResize(DesktopSize { width, height })))),
            Ok(None) => Ok(None),
            Err(error) => Err(ServerError::reason("graphics", format!("{error:#}"))),
        }
    }
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        let (link, pipeline) = (self.link.clone(), self.pipeline.clone());
        loop {
            let link_changed = link.changed.notified();
            let pipeline_changed = pipeline.changed.notified();
            let negotiating = self.output.is_some()
                && pipeline.state() == gfx::State::Negotiating
                && self.since.elapsed() < gfx::NEGOTIATION;
            let update = match pipeline.state() {
                gfx::State::Ready if self.output.is_some() => {
                    // The client's graphics surface starts empty.
                    if !std::mem::replace(&mut self.drawing, true) {
                        link.send(ToBridge::Refresh);
                    }
                    let room = self.output.as_ref().is_some_and(gfx::Output::accepts_frame);
                    self.graphics(room)?
                }
                _ if negotiating => self.graphics(false)?,
                _ => {
                    if std::mem::take(&mut self.drawing) {
                        link.state.lock().unwrap().full = true;
                        link.send(ToBridge::Refresh);
                    }
                    link.take(self.generation, &mut self.queue)
                }
            };
            if let Some(update) = update {
                return Ok(update);
            }
            tokio::select! {
                _ = link_changed => {}
                _ = pipeline_changed => {}
                _ = tokio::time::sleep(gfx::NEGOTIATION.saturating_sub(self.since.elapsed())), if negotiating => {}
            }
        }
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        self.link.unsubscribe(self.generation);
    }
}

struct RemoteInput {
    link: Arc<Link>,
}

impl RdpServerInputHandler for RemoteInput {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let (code, extended, extended1, pressed) = match event {
            KeyboardEvent::Pressed { code, extended, extended1 } => (code, extended, extended1, true),
            KeyboardEvent::Released { code, extended, extended1 } => (code, extended, extended1, false),
            _ => return,
        };
        if extended1 {
            return;
        }
        if let Some(code) = input::key(code, extended) {
            self.link.send(ToBridge::Key { code, pressed });
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        match event {
            MouseEvent::Move { x, y } => self.link.send(ToBridge::Motion { x: u32::from(x), y: u32::from(y) }),
            MouseEvent::Button { x, y, button, pressed } => {
                self.link.send(ToBridge::Motion { x: u32::from(x), y: u32::from(y) });
                if let Some(code) = input::button(button) {
                    self.link.send(ToBridge::Button { code, pressed });
                }
            }
            MouseEvent::VerticalScroll { value } => {
                self.link.send(ToBridge::Axis { horizontal: false, value120: -i32::from(value) })
            }
            MouseEvent::HorizontalScroll { value } => {
                self.link.send(ToBridge::Axis { horizontal: true, value120: i32::from(value) })
            }
            _ => {}
        }
    }
}
