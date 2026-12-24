use std::collections::HashMap;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use yuos_display_control::identity::pidfd_exited;
use yuos_display_control::wire::{
    AuthorityCommand, AuthorityReply, BROKER_RETIRE_TIMEOUT, CompositorCommand, CompositorReply,
    LEASE_MS, LOGIN_SOCKET, LaunchTarget, LoginReply, LoginRequest, monotonic_ms,
};
use yuos_display_control::workload::{SessionGroup, Workload};
use yuos_display_control::{
    Connection, Epoch, Error, InstanceId, KernelLogin, Listener, ProcessIdentity, Received,
};

const MAX_DISPLAYS: usize = 16;
const STARTUP_LIMIT: Duration = Duration::from_secs(20);
const RETIRE_RETRY_MIN: Duration = Duration::from_millis(250);
const RETIRE_RETRY_MAX: Duration = Duration::from_secs(2);
static REGISTRY: OnceLock<Arc<Registry>> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Hooks {
    pub compositor_retired: fn(Epoch, InstanceId) -> Result<(), String>,
    pub retire_epoch: fn(Epoch, Instant) -> Result<(), String>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            compositor_retired: |_, _| Ok(()),
            retire_epoch: |_, _| Ok(()),
        }
    }
}

pub struct Display {
    pub epoch: Epoch,
    pub login: KernelLogin,
    pub host: ProcessIdentity,
    pub wayland_display: Option<String>,
    pub workload: Option<Arc<Workload>>,
    control: SyncSender<GuiCall>,
    launch: SyncSender<LaunchCall>,
    desktop_changes: tokio::sync::watch::Sender<()>,
    verified_retired: Arc<AtomicBool>,
}

impl Display {
    pub fn gui_launcher(&self, launcher: &ProcessIdentity) -> Result<Option<GuiLauncher>, Error> {
        if parent_pid(launcher)? != self.host.pid() {
            return Ok(None);
        }
        self.host.assert_current()?;
        launcher.assert_current()?;
        if std::fs::read_link(format!("/proc/{}/exe", launcher.pid()))?
            != Path::new("/usr/local/bin/yu")
        {
            return Ok(None);
        }
        // Only the protected display Host's exact `yu` child can attest
        // an owner selection. A reviewed App launch uses the same parent
        // and executable, but never receives this argv[0].
        let origin = match yuos_display_control::identity::read_bounded(
            &format!("/proc/{}/cmdline", launcher.pid()),
            16 * 1024,
        ) {
            Ok(args) if args.split('\0').next() == Some(super::OWNER_MENU_YU_ARG0) => {
                GuiLauncher::OwnerSelection
            }
            Ok(_) => GuiLauncher::Other,
            Err(error) => {
                tracing::debug!(%error, "desktop launcher origin unavailable");
                GuiLauncher::Other
            }
        };
        launcher.assert_current()?;
        Ok(Some(origin))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuiLauncher {
    OwnerSelection,
    Other,
}

struct GuiCall {
    command: CompositorCommand,
    descriptors: Vec<OwnedFd>,
    reply: SyncSender<Result<Received<CompositorReply>, Error>>,
    deadline: Instant,
}

struct LaunchCall {
    target: MenuTarget,
    reply: SyncSender<Result<bool, Error>>,
    deadline: Instant,
}

enum MenuTarget {
    Signed {
        target: LaunchTarget,
        uri: Option<String>,
        from_dock: bool,
        owner_selected: bool,
    },
    Native(String),
    Agent,
}

#[derive(Clone)]
pub struct GuiControl {
    pub epoch: Epoch,
    pub owner_uid: u32,
    pub wayland_display: String,
    pub workload: Arc<Workload>,
    sender: SyncSender<GuiCall>,
    launcher: SyncSender<LaunchCall>,
    desktop_changes: tokio::sync::watch::Sender<()>,
    verified_retired: Arc<AtomicBool>,
}

impl GuiControl {
    pub fn desktop(
        &self,
        command: yuos_display_control::desktop::Command,
        deadline: Instant,
    ) -> Result<serde_json::Value, Error> {
        command.validate()?;
        let left = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(2000) as u64;
        if left == 0 {
            return Err(Error::Timeout);
        }
        let instance = InstanceId::random()?;
        let mut packet = self.exchange_packet(
            CompositorCommand::Desktop {
                epoch: self.epoch,
                owner_uid: self.owner_uid,
                instance,
                expires_monotonic_ms: monotonic_ms()?.checked_add(left).ok_or(Error::Timeout)?,
                command,
            },
            Vec::new(),
            deadline,
        )?;
        match packet.message {
            CompositorReply::DesktopResult {
                epoch,
                instance: received,
            } if epoch == self.epoch && received == instance => {
                yuos_display_control::desktop::receive_response(
                    packet.descriptors.pop().ok_or(Error::Identity)?,
                    self.owner_uid,
                )
            }
            CompositorReply::Rejected {
                epoch,
                instance: received,
                ..
            } if epoch == self.epoch && received == instance => {
                Err(Error::Protocol("native desktop effect was refused"))
            }
            _ => Err(Error::Protocol(
                "invalid native desktop effect acknowledgement",
            )),
        }
    }

    pub fn set_selection(
        &self,
        payload: &yuos_display_control::selection::Payload,
        deadline: Instant,
    ) -> Result<bool, Error> {
        let descriptor = payload.sealed()?;
        let left = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(2000) as u64;
        if left == 0 {
            return Err(Error::Timeout);
        }
        let instance = InstanceId::random()?;
        match self.exchange(
            CompositorCommand::SetSelection {
                epoch: self.epoch,
                owner_uid: self.owner_uid,
                instance,
                expires_monotonic_ms: monotonic_ms()?.checked_add(left).ok_or(Error::Timeout)?,
            },
            vec![descriptor],
            deadline,
        )? {
            CompositorReply::SelectionSet {
                epoch,
                instance: received,
            } if epoch == self.epoch && received == instance => Ok(true),
            CompositorReply::Rejected {
                epoch,
                instance: received,
                ..
            } if epoch == self.epoch && received == instance => Ok(false),
            _ => Err(Error::Protocol("invalid selection effect acknowledgement")),
        }
    }

    pub fn of(display: &Mutex<Display>) -> Result<Self, Error> {
        let display = display.lock().map_err(|_| Error::Identity)?;
        let wayland_display = display
            .wayland_display
            .clone()
            .ok_or(Error::Protocol("GUI display is not active"))?;
        Ok(Self {
            epoch: display.epoch,
            owner_uid: display.login.owner_uid,
            wayland_display,
            workload: display.workload.clone().ok_or(Error::Identity)?,
            sender: display.control.clone(),
            launcher: display.launch.clone(),
            desktop_changes: display.desktop_changes.clone(),
            verified_retired: display.verified_retired.clone(),
        })
    }

    pub fn desktop_updates(&self) -> tokio::sync::watch::Receiver<()> {
        self.desktop_changes.subscribe()
    }

    pub fn desktop_changed(&self) {
        self.desktop_changes.send_replace(());
    }

    pub fn launch_owner_app(
        &self,
        target: LaunchTarget,
        from_dock: bool,
        deadline: Instant,
    ) -> Result<(), Error> {
        self.launch_owner_app_uri(target, None, from_dock, deadline)
    }

    pub fn launch_owner_app_uri(
        &self,
        target: LaunchTarget,
        uri: Option<String>,
        from_dock: bool,
        deadline: Instant,
    ) -> Result<(), Error> {
        target.validate()?;
        self.submit_launch(
            MenuTarget::Signed {
                target,
                uri,
                from_dock,
                owner_selected: true,
            },
            deadline,
        )
    }

    pub fn launch_reviewed_app(
        &self,
        target: LaunchTarget,
        deadline: Instant,
    ) -> Result<(), Error> {
        target.validate()?;
        self.submit_launch(
            MenuTarget::Signed {
                target,
                uri: None,
                from_dock: false,
                owner_selected: false,
            },
            deadline,
        )
    }

    pub fn launch_native(&self, desktop_id: String, deadline: Instant) -> Result<(), Error> {
        self.submit_launch(MenuTarget::Native(desktop_id), deadline)
    }

    pub fn show_agent(&self, deadline: Instant) -> Result<(), Error> {
        self.submit_launch(MenuTarget::Agent, deadline)
    }

    fn submit_launch(&self, target: MenuTarget, deadline: Instant) -> Result<(), Error> {
        let (reply, result) = mpsc::sync_channel(1);
        self.launcher
            .try_send(LaunchCall {
                target,
                reply,
                deadline,
            })
            .map_err(|_| Error::Protocol("desktop launcher is unavailable or busy"))?;
        if !result
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| Error::Timeout)??
        {
            return Err(Error::Protocol("desktop session refused the launch"));
        }
        Ok(())
    }

    pub fn lock(&self, deadline: Instant) -> Result<(), Error> {
        let instance = InstanceId::random()?;
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64;
        match self.exchange(
            CompositorCommand::Lock {
                epoch: self.epoch,
                instance,
                expires_monotonic_ms: monotonic_ms()?
                    .saturating_add(remaining.min(super::LOCK_START_MS)),
            },
            Vec::new(),
            deadline,
        )? {
            CompositorReply::Locked {
                epoch,
                instance: received,
            } if epoch == self.epoch && received == instance => Ok(()),
            _ => Err(Error::Protocol("native display lock was not confirmed")),
        }
    }

    pub fn unlock(&self, deadline: Instant) -> Result<bool, Error> {
        let instance = InstanceId::random()?;
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64;
        match self.exchange(
            CompositorCommand::Unlock {
                epoch: self.epoch,
                instance,
                expires_monotonic_ms: monotonic_ms()?
                    .saturating_add(remaining.min(super::LOCK_START_MS)),
            },
            Vec::new(),
            deadline,
        )? {
            CompositorReply::Unlocked {
                epoch,
                instance: received,
            } if epoch == self.epoch && received == instance => Ok(true),
            CompositorReply::Rejected {
                epoch,
                instance: received,
                ..
            } if epoch == self.epoch && received == instance => Ok(false),
            _ => Err(Error::Protocol("native display unlock was not confirmed")),
        }
    }

    pub fn exchange(
        &self,
        command: CompositorCommand,
        descriptors: Vec<OwnedFd>,
        deadline: Instant,
    ) -> Result<CompositorReply, Error> {
        Ok(self
            .exchange_packet(command, descriptors, deadline)?
            .message)
    }

    fn exchange_packet(
        &self,
        command: CompositorCommand,
        descriptors: Vec<OwnedFd>,
        deadline: Instant,
    ) -> Result<Received<CompositorReply>, Error> {
        self.submit(command, descriptors, deadline)?
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| Error::Timeout)?
    }

    fn submit(
        &self,
        command: CompositorCommand,
        descriptors: Vec<OwnedFd>,
        deadline: Instant,
    ) -> Result<Receiver<Result<Received<CompositorReply>, Error>>, Error> {
        let (reply, result) = mpsc::sync_channel(1);
        self.sender
            .try_send(GuiCall {
                command,
                descriptors,
                reply,
                deadline,
            })
            .map_err(|_| Error::Protocol("GUI display control is busy or retired"))?;
        Ok(result)
    }

    pub fn retire(&self, instance: InstanceId, deadline: Instant) -> Result<(), Error> {
        if self.verified_retired.load(Ordering::Acquire) {
            return Ok(());
        }
        let command = CompositorCommand::Retire {
            epoch: self.epoch,
            instance,
        };
        let answer = match self.submit(command, Vec::new(), deadline) {
            Err(_) if self.verified_retired.load(Ordering::Acquire) => return Ok(()),
            answer => answer?,
        };
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let reply = answer.recv_timeout(left.min(Duration::from_millis(50)));
            // A display that ends meanwhile takes its windows along and answers nobody.
            if self.verified_retired.load(Ordering::Acquire) {
                return Ok(());
            }
            match reply {
                Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
                Err(_) => return Err(Error::Timeout),
                Ok(reply) => {
                    return match reply?.message {
                        CompositorReply::Retired {
                            epoch,
                            instance: received,
                        } if epoch == self.epoch && received == instance => Ok(()),
                        _ => Err(Error::Protocol("GUI retirement was not acknowledged")),
                    };
                }
            }
        }
    }
}

pub struct Registry {
    displays: Mutex<HashMap<u32, Arc<Mutex<Display>>>>,
    hooks: Hooks,
}

impl Registry {
    pub fn owner_control(&self, owner: u32, pid: u32) -> Result<GuiControl, Error> {
        if let Ok(raw_pid) = i32::try_from(pid) {
            let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, raw_pid, 0_u32) };
            if raw >= 0 {
                let descriptor = unsafe { OwnedFd::from_raw_fd(raw as i32) };
                if let Ok(peer) = ProcessIdentity::from_pidfd(descriptor.as_fd()) {
                    if peer.uid() == owner {
                        if let Ok(display) = self.for_process(&peer) {
                            return GuiControl::of(display.as_ref());
                        }
                    }
                }
            }
        }
        let entries = self
            .displays
            .lock()
            .map_err(|_| Error::Identity)?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut selected = None;
        for display in entries {
            let state = display.lock().map_err(|_| Error::Identity)?;
            if state.login.owner_uid == owner && state.wayland_display.is_some() {
                state.host.assert_current()?;
                if selected.is_some() {
                    return Err(Error::Protocol(
                        "owner desktop target is ambiguous across displays",
                    ));
                }
                selected = Some(display.clone());
            }
        }
        let display = selected.ok_or(Error::Protocol("owner has no authenticated display"))?;
        GuiControl::of(display.as_ref())
    }

    pub fn get() -> Result<&'static Arc<Self>, Error> {
        REGISTRY.get().ok_or(Error::Protocol(
            "authenticated display service is unavailable",
        ))
    }

    pub fn start(hooks: Hooks) -> Result<Arc<Self>, Error> {
        if ProcessIdentity::current()?.uid() != 0 {
            return Err(Error::Identity);
        }
        if REGISTRY.get().is_some() {
            return Err(Error::Protocol("display service already initialized"));
        }
        prepare_listener_path()?;
        let listener = Listener::bind(Path::new(LOGIN_SOCKET), 0)?;
        let registry = Arc::new(Self {
            displays: Mutex::new(HashMap::new()),
            hooks,
        });
        REGISTRY
            .set(registry.clone())
            .map_err(|_| Error::Protocol("display service initialized concurrently"))?;
        let service = registry.clone();
        std::thread::Builder::new()
            .name("display-login".to_string())
            .spawn(move || {
                loop {
                    match listener.accept() {
                        Ok(Some(connection)) => {
                            if let Err(error) = service.register(connection) {
                                tracing::warn!(%error, "Root display registration refused");
                            }
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                        Err(error) => {
                            tracing::error!(%error, "Root display listener failed");
                            break;
                        }
                    }
                }
            })?;
        Ok(registry)
    }

    fn register(self: &Arc<Self>, connection: Connection) -> Result<(), Error> {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut packet = connection.receive_first::<LoginRequest>(0, deadline)?;
        let authenticator = packet.sender;
        let login = KernelLogin::of(&authenticator)?;
        let anchor = SessionGroup::of(&authenticator)?;
        let (reconnected, session_anchor) = match packet.message {
            LoginRequest::Register {} => (None, anchor.clone()),
            LoginRequest::Reconnect {
                epoch,
                wayland_display,
            } => {
                let session_anchor = anchor.session_parent(epoch)?;
                let workload_fd = packet.descriptors.pop().ok_or(Error::Identity)?;
                let workload = Arc::new(Workload::receive(workload_fd, &session_anchor, epoch)?);
                (Some((epoch, wayland_display, workload)), session_anchor)
            }
        };
        let host_pidfd = packet.descriptors.pop().ok_or(Error::Identity)?;
        let host = ProcessIdentity::from_pidfd(host_pidfd.as_fd())?;
        let channel = Connection::from_owned(packet.descriptors.pop().ok_or(Error::Identity)?)?;
        let valid_lineage = if reconnected.is_some() {
            host == authenticator
        } else {
            parent_pid(&host)? == authenticator.pid()
        };
        if host.uid() != 0
            || channel.peer()? != authenticator
            || KernelLogin::of(&host)? != login
            || SessionGroup::of(&host)?.path() != anchor.path()
            || !valid_lineage
        {
            return Err(Error::Identity);
        }
        let (epoch, wayland_display, workload) = match reconnected {
            Some((epoch, wayland_display, workload)) => {
                (epoch, Some(wayland_display), Some(workload))
            }
            None => (Epoch::random()?, None, None),
        };
        let (control, requests) = mpsc::sync_channel(16);
        let (launch, launches) = mpsc::sync_channel(1);
        let display = Arc::new(Mutex::new(Display {
            epoch,
            login,
            host: host.clone(),
            wayland_display,
            workload,
            control,
            launch,
            desktop_changes: tokio::sync::watch::channel(()).0,
            verified_retired: Arc::new(AtomicBool::new(false)),
        }));
        self.insert_display(login.session_id, display.clone())?;
        let result = (|| {
            channel.send(
                &AuthorityCommand::Bind {
                    epoch,
                    owner_uid: login.owner_uid,
                    audit_session: login.session_id,
                },
                &[],
                deadline,
            )?;
            let broker_pidfd = ProcessIdentity::current()?.pidfd()?;
            connection.send(
                &LoginReply::Registered { epoch },
                &[broker_pidfd.as_fd()],
                deadline,
            )?;
            let registry = self.clone();
            let hooks = self.hooks;
            let authenticator_pidfd = authenticator.pidfd()?;
            std::thread::Builder::new()
                .name("display-authority".to_string())
                .spawn(move || {
                    let result = monitor(
                        &display,
                        &channel,
                        &session_anchor,
                        &host,
                        &host_pidfd,
                        &authenticator_pidfd,
                        &requests,
                        &launches,
                        hooks,
                    );
                    let needs_retirement = result.is_err() && host_exits(&host_pidfd);
                    if let Err(error) = result {
                        tracing::error!(%error, "display authority retired after failure");
                    }
                    registry.finish_retirement(login.session_id, &display, || {
                        if needs_retirement {
                            retire_display(&display, &channel, hooks)
                        } else {
                            Ok(())
                        }
                    });
                })?;
            Ok(())
        })();
        if result.is_err() {
            self.displays
                .lock()
                .map_err(|_| Error::Identity)?
                .remove(&login.session_id);
        }
        result
    }

    fn insert_display(&self, session: u32, display: Arc<Mutex<Display>>) -> Result<(), Error> {
        let mut displays = self.displays.lock().map_err(|_| Error::Identity)?;
        if displays.len() >= MAX_DISPLAYS && !displays.contains_key(&session) {
            return Err(Error::Protocol(
                "duplicate login or display capacity exceeded",
            ));
        }
        displays.insert(session, display);
        Ok(())
    }

    fn finish_retirement<F>(&self, session: u32, display: &Arc<Mutex<Display>>, mut retire: F)
    where
        F: FnMut() -> Result<(), Error>,
    {
        let mut delay = RETIRE_RETRY_MIN;
        loop {
            let result = retire().and_then(|()| {
                let mut entries = self.displays.lock().map_err(|_| Error::Identity)?;
                if entries
                    .get(&session)
                    .is_some_and(|entry| Arc::ptr_eq(entry, display))
                {
                    entries.remove(&session);
                    tracing::info!(session, "checked display retirement complete");
                }
                Ok(())
            });
            match result {
                Ok(()) => return,
                Err(error) => {
                    tracing::error!(%error, session,
                        retry_ms = delay.as_millis(),
                        "display retirement remains quarantined; retrying");
                    std::thread::sleep(delay);
                    delay = delay.saturating_mul(2).min(RETIRE_RETRY_MAX);
                }
            }
        }
    }

    /// Epoch of the ready authenticated display for one kernel login.
    /// A logout retires the display, so the epoch changes or disappears.
    pub fn login_epoch(&self, owner_uid: u32, session_id: u32) -> Option<Epoch> {
        let display = self.displays.lock().ok()?.get(&session_id).cloned()?;
        let state = display.lock().ok()?;
        (state.login.owner_uid == owner_uid
            && state.wayland_display.is_some()
            && state.host.assert_current().is_ok())
        .then_some(state.epoch)
    }

    /// Kernel sessions in which `owner_uid` has a display.
    pub fn owner_sessions(&self, owner_uid: u32) -> Vec<u32> {
        let displays: Vec<_> = match self.displays.lock() {
            Ok(displays) => displays
                .iter()
                .map(|(session, display)| (*session, display.clone()))
                .collect(),
            Err(_) => return Vec::new(),
        };
        displays
            .into_iter()
            .filter(|(_, display)| {
                display
                    .lock()
                    .is_ok_and(|state| state.login.owner_uid == owner_uid)
            })
            .map(|(session, _)| session)
            .collect()
    }

    pub fn for_process(&self, process: &ProcessIdentity) -> Result<Arc<Mutex<Display>>, Error> {
        let login = KernelLogin::of(process)?;
        if process.uid() != login.owner_uid {
            return Err(Error::Identity);
        }
        let display = self
            .displays
            .lock()
            .map_err(|_| Error::Identity)?
            .get(&login.session_id)
            .cloned()
            .ok_or(Error::Protocol("this login has no authenticated display"))?;
        {
            let state = display.lock().map_err(|_| Error::Identity)?;
            if state.login != login || state.wayland_display.is_none() {
                return Err(Error::Protocol("authenticated display is not ready"));
            }
            state.host.assert_current()?;
        }
        Ok(display)
    }
}

#[allow(clippy::too_many_arguments)]
fn monitor(
    display: &Mutex<Display>,
    channel: &Connection,
    anchor: &SessionGroup,
    host: &ProcessIdentity,
    host_pidfd: &OwnedFd,
    authenticator_pidfd: &OwnedFd,
    requests: &Receiver<GuiCall>,
    launches: &Receiver<LaunchCall>,
    hooks: Hooks,
) -> Result<(), Error> {
    let started = Instant::now();
    let desktop_changes = display
        .lock()
        .map_err(|_| Error::Identity)?
        .desktop_changes
        .clone();
    let mut pending = HashMap::<InstanceId, (u8, GuiCall)>::new();
    let mut timed_out = std::collections::HashSet::new();
    let mut launch_pending: Option<(InstanceId, LaunchCall)> = None;
    let mut heartbeat = Instant::now();
    loop {
        if pidfd_exited(host_pidfd.as_fd())? || pidfd_exited(authenticator_pidfd.as_fd())? {
            return Err(Error::Closed);
        }
        let (epoch, ready) = {
            let state = display.lock().map_err(|_| Error::Identity)?;
            (state.epoch, state.wayland_display.is_some())
        };
        if !ready && started.elapsed() >= STARTUP_LIMIT {
            return Err(Error::Timeout);
        }
        // A stalled host must not fill its socket with renewals the lease does not need.
        if Instant::now() >= heartbeat {
            match channel.send(
                &AuthorityCommand::Heartbeat {
                    epoch,
                    expires_monotonic_ms: monotonic_ms()?
                        .checked_add(LEASE_MS)
                        .ok_or(Error::Timeout)?,
                },
                &[],
                Instant::now() + Duration::from_millis(250),
            ) {
                Ok(()) | Err(Error::Timeout) => {}
                Err(error) => return Err(error),
            }
            heartbeat = Instant::now() + Duration::from_millis(LEASE_MS / 10);
        }
        if launch_pending
            .as_ref()
            .is_some_and(|(_, call)| Instant::now() >= call.deadline)
        {
            if let Some((_, call)) = launch_pending.take() {
                let _ = call.reply.send(Err(Error::Timeout));
            }
        }
        if launch_pending.is_none() {
            if let Ok(call) = launches.try_recv() {
                let remaining = call.deadline.saturating_duration_since(Instant::now());
                if ready && !remaining.is_zero() {
                    let request = InstanceId::random()?;
                    let expires_monotonic_ms =
                        monotonic_ms()?.saturating_add(remaining.as_millis().min(2000) as u64);
                    let command = match &call.target {
                        MenuTarget::Signed {
                            target,
                            uri,
                            from_dock,
                            owner_selected,
                        } => AuthorityCommand::Launch {
                            epoch,
                            request,
                            expires_monotonic_ms,
                            target: target.clone(),
                            uri: uri.clone(),
                            from_dock: *from_dock,
                            owner_selected: *owner_selected,
                        },
                        MenuTarget::Native(desktop_id) => AuthorityCommand::LaunchNative {
                            epoch,
                            request,
                            expires_monotonic_ms,
                            desktop_id: desktop_id.clone(),
                        },
                        MenuTarget::Agent => AuthorityCommand::ShowAgent {
                            epoch,
                            request,
                            expires_monotonic_ms,
                        },
                    };
                    channel.send(&command, &[], call.deadline)?;
                    launch_pending = Some((request, call));
                } else {
                    let _ = call.reply.send(Err(Error::Protocol(
                        "desktop launch expired or display ended",
                    )));
                }
            }
        }
        while let Ok(call) = requests.try_recv() {
            let admission = control_target(&call.command, epoch).and_then(|(instance, kind)| {
                if !ready || pending.len() >= 16 || pending.contains_key(&instance) {
                    return Err(Error::Protocol(
                        "GUI control is not ready or already pending",
                    ));
                }
                if Instant::now() >= call.deadline {
                    return Err(Error::Timeout);
                }
                Ok((instance, kind))
            });
            match admission {
                Ok((instance, kind)) => {
                    let descriptors: Vec<_> = call.descriptors.iter().map(AsFd::as_fd).collect();
                    channel.send(
                        &AuthorityCommand::Gui {
                            command: call.command.clone(),
                        },
                        &descriptors,
                        call.deadline,
                    )?;
                    pending.insert(instance, (kind, call));
                }
                Err(error) => {
                    if call.reply.send(Err(error)).is_err() {
                        tracing::debug!("GUI control requester ended before admission");
                    }
                }
            }
        }
        let expired: Vec<_> = pending
            .iter()
            .filter_map(|(instance, (_, call))| {
                (Instant::now() >= call.deadline).then_some(*instance)
            })
            .collect();
        for instance in expired {
            let (kind, call) = pending.remove(&instance).ok_or(Error::Identity)?;
            if call.reply.send(Err(Error::Timeout)).is_err() {
                tracing::debug!("expired GUI control requester already ended");
            }
            timed_out.insert(instance);
            if timed_out.len() > 4096 {
                return Err(Error::Protocol(
                    "GUI control retirement correlation limit reached",
                ));
            }
            if !matches!(kind, 6..=8) {
                match channel.send(
                    &AuthorityCommand::Gui {
                        command: CompositorCommand::Retire { epoch, instance },
                    },
                    &[],
                    Instant::now() + Duration::from_secs(2),
                ) {
                    Ok(()) | Err(Error::Timeout) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        for index in 0..32 {
            if index > 0 && !channel.readable()? {
                break;
            }
            match channel
                .receive::<AuthorityReply>(host, Instant::now() + Duration::from_millis(100))
            {
                Ok(mut packet) => match packet.message {
                    AuthorityReply::Prepared {
                        epoch: received_epoch,
                    } => {
                        let mut state = display.lock().map_err(|_| Error::Identity)?;
                        if received_epoch != epoch || state.workload.is_some() {
                            return Err(Error::Protocol("duplicate or stale display preparation"));
                        }
                        state.workload = Some(Arc::new(Workload::receive(
                            packet.descriptors.pop().ok_or(Error::Identity)?,
                            anchor,
                            epoch,
                        )?));
                        channel.send(
                            &AuthorityCommand::Prepared { epoch },
                            &[],
                            Instant::now() + Duration::from_millis(250),
                        )?;
                    }
                    AuthorityReply::Ready {
                        epoch: received_epoch,
                        wayland_display,
                    } => {
                        let mut state = display.lock().map_err(|_| Error::Identity)?;
                        if received_epoch != epoch
                            || state.workload.is_none()
                            || state.wayland_display.is_some()
                        {
                            return Err(Error::Protocol(
                                "unprepared, duplicate or stale display readiness",
                            ));
                        }
                        state.wayland_display = Some(wayland_display);
                    }
                    AuthorityReply::Retired {
                        epoch: received_epoch,
                    } if received_epoch == epoch => {
                        retire_display(display, channel, hooks)?;
                        channel.send(
                            &AuthorityCommand::Retired { epoch },
                            &[],
                            Instant::now() + Duration::from_millis(250),
                        )?;
                        return Ok(());
                    }
                    AuthorityReply::Launch {
                        epoch: received_epoch,
                        request,
                        submitted,
                    } if received_epoch == epoch => {
                        if launch_pending
                            .as_ref()
                            .is_some_and(|(id, _)| *id == request)
                        {
                            if let Some((_, call)) = launch_pending.take() {
                                let _ = call.reply.send(Ok(submitted));
                            }
                        }
                    }
                    AuthorityReply::Gui {
                        reply: CompositorReply::DesktopChanged { epoch: received },
                    } if ready && received == epoch => {
                        desktop_changes.send_replace(());
                    }
                    AuthorityReply::Gui { reply } => {
                        let (instance, kind) = reply_target(&reply, epoch)?;
                        if kind == 3 {
                            timed_out.remove(&instance);
                        }
                        if matches!(kind, 3 | 5) {
                            (hooks.compositor_retired)(epoch, instance).map_err(|_| {
                                Error::Protocol("GUI retirement notification failed")
                            })?;
                        }
                        if kind == 5 {
                            tracing::debug!(instance = %Epoch(instance.0).label(),
                                "compositor ended an inactive GUI instance");
                            continue;
                        }
                        let Some((expected, call)) = pending.remove(&instance) else {
                            if kind == 3 {
                                tracing::info!(instance = %Epoch(instance.0).label(),
                                    "compositor retired an expired GUI instance");
                                continue;
                            }
                            if timed_out.contains(&instance) {
                                tracing::warn!(instance = %Epoch(instance.0).label(),
                                    "ignoring a late response for an already retiring GUI instance");
                                continue;
                            }
                            return Err(Error::Protocol("unsolicited GUI control response"));
                        };
                        if expected != kind && kind != 4 && kind != 3 {
                            return Err(Error::Protocol("GUI control response changed transition"));
                        }
                        if call
                            .reply
                            .send(Ok(Received {
                                message: reply,
                                descriptors: packet.descriptors,
                                sender: packet.sender,
                            }))
                            .is_err()
                            && !matches!(expected, 6..=8)
                        {
                            tracing::warn!(
                                "GUI control requester disappeared; retiring its instance"
                            );
                            match channel.send(
                                &AuthorityCommand::Gui {
                                    command: CompositorCommand::Retire { epoch, instance },
                                },
                                &[],
                                Instant::now() + Duration::from_secs(2),
                            ) {
                                Ok(()) | Err(Error::Timeout) => {}
                                Err(error) => return Err(error),
                            }
                        }
                    }
                    _ => return Err(Error::Protocol("stale display epoch")),
                },
                Err(Error::Timeout) => break,
                Err(error) => return Err(error),
            }
        }
    }
}

fn control_target(command: &CompositorCommand, expected: Epoch) -> Result<(InstanceId, u8), Error> {
    let (epoch, instance, kind) = match command {
        CompositorCommand::Creator {
            epoch, instance, ..
        } => (*epoch, *instance, 1),
        CompositorCommand::Refresh {
            epoch, instance, ..
        } => (*epoch, *instance, 2),
        CompositorCommand::Retire { epoch, instance } => (*epoch, *instance, 3),
        CompositorCommand::SetSelection {
            epoch, instance, ..
        } => (*epoch, *instance, 6),
        CompositorCommand::Desktop {
            epoch, instance, ..
        } => (*epoch, *instance, 7),
        CompositorCommand::Lock {
            epoch, instance, ..
        } => (*epoch, *instance, 8),
        CompositorCommand::Unlock {
            epoch, instance, ..
        } => (*epoch, *instance, 9),
        _ => return Err(Error::Protocol("invalid GUI control transition")),
    };
    if epoch != expected {
        return Err(Error::Protocol("GUI control used a stale epoch"));
    }
    Ok((instance, kind))
}

fn reply_target(reply: &CompositorReply, expected: Epoch) -> Result<(InstanceId, u8), Error> {
    let (epoch, instance, kind) = match reply {
        CompositorReply::CreatorReady { epoch, instance } => (*epoch, *instance, 1),
        CompositorReply::Refreshed { epoch, instance } => (*epoch, *instance, 2),
        CompositorReply::Retired { epoch, instance } => (*epoch, *instance, 3),
        CompositorReply::InstanceEnded { epoch, instance } => (*epoch, *instance, 5),
        CompositorReply::SelectionSet { epoch, instance } => (*epoch, *instance, 6),
        CompositorReply::DesktopResult { epoch, instance } => (*epoch, *instance, 7),
        CompositorReply::Locked { epoch, instance } => (*epoch, *instance, 8),
        CompositorReply::Unlocked { epoch, instance } => (*epoch, *instance, 9),
        CompositorReply::Rejected {
            epoch, instance, ..
        } => (*epoch, *instance, 4),
        _ => return Err(Error::Protocol("invalid GUI control response")),
    };
    if epoch != expected {
        return Err(Error::Protocol("GUI response used a stale epoch"));
    }
    Ok((instance, kind))
}

/// Whether the display host is gone. A dying host closes its connection a
/// moment before it counts as exited.
fn host_exits(host: &OwnedFd) -> bool {
    let limit = Instant::now() + Duration::from_secs(2);
    loop {
        if pidfd_exited(host.as_fd()).unwrap_or(true) {
            return true;
        }
        if Instant::now() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn retire_display(
    display: &Mutex<Display>,
    channel: &Connection,
    hooks: Hooks,
) -> Result<(), Error> {
    let deadline = Instant::now() + BROKER_RETIRE_TIMEOUT;
    let (epoch, workload, verified_retired) = {
        let mut state = display.lock().map_err(|_| Error::Identity)?;
        state.wayland_display = None;
        (
            state.epoch,
            state.workload.clone(),
            state.verified_retired.clone(),
        )
    };
    let send = channel.send(
        &AuthorityCommand::Shutdown { epoch },
        &[],
        (Instant::now() + Duration::from_millis(250)).min(deadline),
    );
    if !verified_retired.load(Ordering::Acquire) {
        if let Some(workload) = workload {
            workload.retire(deadline)?;
        }
        // PAM may remove this empty cgroup while GUI services finish retiring.
        verified_retired.store(true, Ordering::Release);
    }
    (hooks.retire_epoch)(epoch, deadline)
        .map_err(|error| Error::Io(std::io::Error::other(error)))?;
    if let Err(error) = send {
        tracing::debug!(%error, "display control already unavailable during retirement");
    }
    Ok(())
}

pub fn parent_pid(process: &ProcessIdentity) -> Result<i32, Error> {
    let stat = yuos_display_control::identity::read_bounded(
        &format!("/proc/{}/stat", process.pid()),
        8192,
    )?;
    stat.rsplit_once(')')
        .ok_or(Error::Identity)?
        .1
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or(Error::Identity)
}

fn prepare_listener_path() -> Result<(), Error> {
    let path = Path::new(LOGIN_SOCKET);
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.uid() != 0 || !metadata.file_type().is_socket() || metadata.nlink() != 1 {
                return Err(Error::Protocol("unsafe existing display login socket"));
            }
            match Connection::connect(path) {
                Ok(_) => return Err(Error::Protocol("display login service is already running")),
                Err(Error::Io(error)) if error.raw_os_error() == Some(libc::ECONNREFUSED) => {
                    std::fs::remove_file(path)?;
                }
                Err(error) => return Err(error),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/registry.rs"
    ));
}
