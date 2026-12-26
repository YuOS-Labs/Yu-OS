use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use yuos_display_control::identity::pidfd_exited;
use yuos_display_control::wire::{
    monotonic_ms, AuthorityCommand, AuthorityReply, CompositorCommand, CompositorReply, GuiRefusal,
    LaunchTarget, PamCommand, PamReply, SessionEvent, SessionRequest, COMPOSITOR,
    HOST_RETIRE_TIMEOUT, LEASE_BOUND_MS, LEASE_MS, MENU_LAUNCH_DIGEST, MENU_LAUNCH_PUBLISHER,
    SESSION_DIRECTORY,
};
use yuos_display_control::{
    Connection, Epoch, Error, InstanceId, KernelLogin, Listener, ProcessIdentity,
};
use yuos_display_registry::containment::{self, Containment};
use yuos_display_registry::{
    registry::parent_pid, DESKTOP_NAMES, DESKTOP_SESSION, OWNER_MENU_YU_ARG0, SHELL_APP,
};

use super::locker::{Locker, Status as LockStatus, LOCK_START_MS};
use super::session::SessionWatcher;
use super::sleep::{SleepEvent, SleepWatcher};

const STARTUP: Duration = Duration::from_secs(20);
const STOP: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(10);
const CONTROL_IO: Duration = Duration::from_secs(2);
const MAX_SUBSCRIBERS: usize = 32;
const MAX_APP_LAUNCHERS: usize = 16;
/// The Shell's exit status for "Log out"; after any other exit it starts again.
const SHELL_LOGGED_OUT: i32 = 10;

struct Controllers {
    parent: ProcessIdentity,
    parent_pidfd: OwnedFd,
    pam: Connection,
    broker: ProcessIdentity,
    broker_pidfd: OwnedFd,
    authority: Connection,
    authority_closed: bool,
    epoch: Epoch,
    login: KernelLogin,
    expires_ms: u64,
    locale: yuos_display_control::locale::LocaleEnvironment,
}

impl Controllers {
    fn receive() -> Result<Self, Error> {
        let current = ProcessIdentity::current()?;
        let parent = ProcessIdentity::parent()?;
        if current.uid() != 0
            || parent.uid() != 0
            || std::env::args_os().skip(1).collect::<Vec<_>>() != ["--supervisor"]
            || std::env::vars_os().next().is_some()
        {
            return Err(Error::Identity);
        }
        let login = KernelLogin::of(&current)?;
        if KernelLogin::of(&parent)? != login {
            return Err(Error::UnauthenticatedLogin);
        }
        // Only the Root PAM spawner supplies these inherited, otherwise closed descriptors.
        let pam = unsafe { Connection::inherit(3) }?;
        let authority = unsafe { Connection::inherit(4) }?;
        if pam.peer()? != parent || authority.peer()? != parent {
            return Err(Error::Identity);
        }
        let deadline = Instant::now() + STARTUP;
        let mut start = pam.receive::<PamCommand>(&parent, deadline)?;
        let PamCommand::Start { epoch, locale } = start.message else {
            return Err(Error::Protocol("display supervisor has no PAM start"));
        };
        let broker_pidfd = start.descriptors.pop().ok_or(Error::Identity)?;
        let broker = ProcessIdentity::from_pidfd(broker_pidfd.as_fd())?;
        if broker.uid() != 0 || broker == parent || broker == current {
            return Err(Error::Identity);
        }
        let binding = authority.receive::<AuthorityCommand>(&broker, deadline)?;
        if !matches!(binding.message, AuthorityCommand::Bind {
            epoch: bound, owner_uid, audit_session,
        } if bound == epoch && owner_uid == login.owner_uid && audit_session == login.session_id)
        {
            return Err(Error::Protocol("PAM and broker display bindings differ"));
        }
        let parent_pidfd = parent.pidfd()?;
        let mut controllers = Self {
            parent,
            parent_pidfd,
            pam,
            broker,
            broker_pidfd,
            authority,
            authority_closed: false,
            epoch,
            login,
            expires_ms: 0,
            locale,
        };
        controllers.heartbeat(deadline)?;
        Ok(controllers)
    }

    fn heartbeat(&mut self, deadline: Instant) -> Result<(), Error> {
        match self
            .authority
            .receive::<AuthorityCommand>(&self.broker, deadline)?
            .message
        {
            AuthorityCommand::Heartbeat {
                epoch,
                expires_monotonic_ms,
            } => self.renew(epoch, expires_monotonic_ms),
            _ => Err(Error::Protocol("expected authenticated display heartbeat")),
        }
    }

    fn renew(&mut self, epoch: Epoch, expires: u64) -> Result<(), Error> {
        let now = monotonic_ms()?;
        if epoch != self.epoch || expires > now.saturating_add(LEASE_BOUND_MS) {
            return Err(Error::Protocol("invalid display authority lease"));
        }
        self.expires_ms = expires.max(now.saturating_add(LEASE_MS));
        Ok(())
    }

    fn assert_live(&self) -> Result<(), Error> {
        let _ = (self.expires_ms, &self.broker_pidfd);
        if pidfd_exited(self.parent_pidfd.as_fd())? {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn live_io_deadline(&self) -> Result<Instant, Error> {
        Ok(Instant::now() + CONTROL_IO)
    }

    fn wait_authority(&mut self, retired: bool, deadline: Instant) -> Result<(), Error> {
        loop {
            let packet = self
                .authority
                .receive::<AuthorityCommand>(&self.broker, deadline)?;
            match packet.message {
                AuthorityCommand::Prepared { epoch } if !retired && epoch == self.epoch => {
                    return Ok(());
                }
                AuthorityCommand::Retired { epoch } if retired && epoch == self.epoch => {
                    return Ok(());
                }
                AuthorityCommand::Heartbeat { epoch, .. } if retired && epoch == self.epoch => {}
                AuthorityCommand::Gui { .. } if retired => {
                    // This workload is already dead. Queued requests cannot run or renew it.
                }
                AuthorityCommand::Launch { epoch, .. }
                | AuthorityCommand::LaunchNative { epoch, .. }
                | AuthorityCommand::ShowAgent { epoch, .. }
                    if retired && epoch == self.epoch => {}
                AuthorityCommand::Heartbeat {
                    epoch,
                    expires_monotonic_ms,
                } => {
                    if epoch != self.epoch {
                        return Err(Error::Protocol("invalid display authority lease"));
                    }
                    if expires_monotonic_ms <= monotonic_ms()? && self.authority.readable()? {
                        continue;
                    }
                    self.renew(epoch, expires_monotonic_ms)?;
                }
                AuthorityCommand::Shutdown { epoch } if retired && epoch == self.epoch => {}
                _ => return Err(Error::Protocol("unexpected display authority transition")),
            }
        }
    }
}

struct Supervisor {
    controllers: Controllers,
    containment: Containment,
    compositor: Child,
    compositor_identity: ProcessIdentity,
    compositor_pidfd: OwnedFd,
    control: Connection,
    display: String,
    listener: Option<Listener>,
    subscribers: Vec<Subscriber>,
    launchers: Vec<(Option<String>, ChildProcess)>,
    shell_started: bool,
    shell: Option<(ProcessIdentity, ChildProcess)>,
    locker: Option<Locker>,
    locker_request: Option<InstanceId>,
    session: Option<SessionWatcher>,
    sleep: Option<SleepWatcher>,
    sleep_state: SleepState,
    last_reconnect: Option<Instant>,
}

enum SleepState {
    Awake,
    Preparing(Instant),
    WaitingForResume,
}

struct ChildProcess {
    child: Child,
    pidfd: OwnedFd,
}

fn track_child(child: Child) -> Result<ChildProcess, Error> {
    let pidfd = match ProcessIdentity::child(&child).and_then(|identity| identity.pidfd()) {
        Ok(pidfd) => pidfd,
        Err(error) => {
            let mut child = child;
            if let Err(kill_error) = child.kill() {
                eprintln!("failed to stop untracked desktop child: {kill_error}");
            }
            if let Err(wait_error) = child.wait() {
                eprintln!("failed to reap untracked desktop child: {wait_error}");
            }
            return Err(error);
        }
    };
    Ok(ChildProcess { child, pidfd })
}

struct Subscriber {
    connection: Connection,
    process: ProcessIdentity,
    pidfd: OwnedFd,
}

impl Supervisor {
    fn start(mut controllers: Controllers) -> Result<Self, Error> {
        let containment = Containment::prepare(&controllers.parent, controllers.epoch)?;
        containment::set_oom_score_adj(b"-900");
        let descriptor = containment.workload.duplicate()?;
        let deadline = Instant::now() + STARTUP;
        controllers.pam.send(
            &PamReply::Prepared {
                epoch: controllers.epoch,
            },
            &[descriptor.as_fd()],
            deadline,
        )?;
        controllers.authority.send(
            &AuthorityReply::Prepared {
                epoch: controllers.epoch,
            },
            &[descriptor.as_fd()],
            deadline,
        )?;
        let prepared = controllers
            .pam
            .receive::<PamCommand>(&controllers.parent, deadline)?;
        if !matches!(prepared.message, PamCommand::Prepared { epoch } if epoch == controllers.epoch)
        {
            return Err(Error::Protocol("PAM did not retain display containment"));
        }
        controllers.wait_authority(false, deadline)?;
        controllers.assert_live()?;
        let session = SessionWatcher::start(controllers.login.session_id)?;
        let sleep = SleepWatcher::start()?;
        let (control, child_control) = Connection::pair()?;
        let mut compositor = spawn_compositor(&controllers, &containment, child_control)?;
        let (identity, compositor_pidfd) = match ProcessIdentity::child(&compositor)
            .and_then(|identity| Ok((identity.pidfd()?, identity)))
        {
            Ok((pidfd, identity)) => (identity, pidfd),
            Err(error) => {
                containment.workload.retire(Instant::now() + STOP)?;
                compositor.wait()?;
                return Err(error);
            }
        };
        let mut supervisor = Self {
            controllers,
            containment,
            compositor,
            compositor_identity: identity,
            compositor_pidfd,
            control,
            display: String::new(),
            listener: None,
            subscribers: Vec::new(),
            launchers: Vec::new(),
            shell_started: false,
            shell: None,
            locker: None,
            locker_request: None,
            session,
            sleep,
            sleep_state: SleepState::Awake,
            last_reconnect: None,
        };
        supervisor.control.send(
            &CompositorCommand::Initialize {
                epoch: supervisor.controllers.epoch,
                owner_uid: supervisor.controllers.login.owner_uid,
                audit_session: supervisor.controllers.login.session_id,
            },
            &[],
            deadline,
        )?;
        supervisor.control.send(
            &CompositorCommand::Heartbeat {
                epoch: supervisor.controllers.epoch,
                expires_monotonic_ms: supervisor.controllers.expires_ms,
            },
            &[],
            deadline,
        )?;
        let ready = loop {
            supervisor.poll_authority()?;
            supervisor.controllers.assert_live()?;
            if pidfd_exited(supervisor.compositor_pidfd.as_fd())? {
                return Err(Error::Protocol("compositor exited before activation"));
            }
            if supervisor.control.readable()? {
                break supervisor
                    .control
                    .receive::<CompositorReply>(&supervisor.compositor_identity, deadline)?;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            supervisor.wait_for_activity(Some(deadline))?;
        };
        match ready.message {
            CompositorReply::Ready {
                epoch,
                wayland_display,
            } if epoch == supervisor.controllers.epoch => supervisor.display = wayland_display,
            _ => {
                return Err(Error::Protocol(
                    "actual compositor did not acknowledge activation",
                ));
            }
        }
        ensure_session_directory()?;
        let endpoint = Path::new(SESSION_DIRECTORY).join(format!(
            "login-{}.sock",
            supervisor.controllers.login.session_id
        ));
        supervisor.listener = Some(Listener::bind(
            &endpoint,
            supervisor.controllers.login.owner_uid,
        )?);
        supervisor.controllers.authority.send(
            &AuthorityReply::Ready {
                epoch: supervisor.controllers.epoch,
                wayland_display: supervisor.display.clone(),
            },
            &[],
            deadline,
        )?;
        supervisor.controllers.pam.send(
            &PamReply::Ready {
                epoch: supervisor.controllers.epoch,
            },
            &[],
            deadline,
        )?;
        Ok(supervisor)
    }

    fn try_reconnect_authority(&mut self) {
        if self.display.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .last_reconnect
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_millis(200))
        {
            return;
        }
        self.last_reconnect = Some(now);
        let socket = Path::new(yuos_display_control::wire::LOGIN_SOCKET);
        if !socket.exists() {
            return;
        }
        let _ = (|| -> Result<(), Error> {
            let deadline = Instant::now() + CONTROL_IO;
            let broker_conn = Connection::connect(socket)?;
            let broker_identity = broker_conn.peer()?;
            if broker_identity.uid() != 0 {
                return Err(Error::Identity);
            }
            let (new_authority, broker_channel) = Connection::pair()?;
            let host_pidfd = ProcessIdentity::current()?.pidfd()?;
            let workload_fd = self.containment.workload.duplicate()?;
            broker_conn.send(
                &yuos_display_control::wire::LoginRequest::Reconnect {
                    epoch: self.controllers.epoch,
                    wayland_display: self.display.clone(),
                },
                &[
                    broker_channel.as_fd(),
                    host_pidfd.as_fd(),
                    workload_fd.as_fd(),
                ],
                deadline,
            )?;
            let binding = new_authority.receive::<AuthorityCommand>(&broker_identity, deadline)?;
            if !matches!(binding.message, AuthorityCommand::Bind { epoch, owner_uid, audit_session }
                if epoch == self.controllers.epoch
                    && owner_uid == self.controllers.login.owner_uid
                    && audit_session == self.controllers.login.session_id)
            {
                return Err(Error::Protocol("reconnected broker binding mismatch"));
            }
            let mut reply = broker_conn
                .receive::<yuos_display_control::wire::LoginReply>(&broker_identity, deadline)?;
            let yuos_display_control::wire::LoginReply::Registered { epoch } = reply.message;
            if epoch != self.controllers.epoch {
                return Err(Error::Protocol("reconnected broker epoch mismatch"));
            }
            let broker_pidfd = reply.descriptors.pop().ok_or(Error::Identity)?;
            self.controllers.broker = broker_identity;
            self.controllers.broker_pidfd = broker_pidfd;
            self.controllers.authority = new_authority;
            self.controllers.authority_closed = false;
            Ok(())
        })();
    }

    fn poll_authority(&mut self) -> Result<(), Error> {
        if !self.controllers.authority_closed
            && pidfd_exited(self.controllers.broker_pidfd.as_fd())?
        {
            self.controllers.authority_closed = true;
        }
        if self.controllers.authority_closed {
            self.try_reconnect_authority();
            if self.controllers.authority_closed {
                return Ok(());
            }
        }
        for _ in 0..64 {
            match self.controllers.authority.readable() {
                Ok(true) => {}
                Ok(false) => break,
                Err(_) => {
                    self.controllers.authority_closed = true;
                    break;
                }
            }
            let packet = match self
                .controllers
                .authority
                .receive::<AuthorityCommand>(&self.controllers.broker, Instant::now() + CONTROL_IO)
            {
                Ok(packet) => packet,
                Err(_) => {
                    self.controllers.authority_closed = true;
                    break;
                }
            };
            if let AuthorityCommand::Heartbeat {
                epoch,
                expires_monotonic_ms,
            } = packet.message
            {
                if epoch != self.controllers.epoch {
                    return Err(Error::Protocol("invalid display authority lease"));
                }
                if expires_monotonic_ms <= monotonic_ms()?
                    && self.controllers.authority.readable()?
                {
                    continue;
                }
                self.controllers.renew(epoch, expires_monotonic_ms)?;
                self.controllers.assert_live()?;
                let forwarded_expires = self.controllers.expires_ms;
                match self.control.send(
                    &CompositorCommand::Heartbeat {
                        epoch,
                        expires_monotonic_ms: forwarded_expires,
                    },
                    &[],
                    self.controllers.live_io_deadline()?,
                ) {
                    Ok(()) | Err(Error::Timeout) => {}
                    Err(error) => return Err(error),
                }
                continue;
            }
            self.controllers.assert_live()?;
            match packet.message {
                AuthorityCommand::Heartbeat { .. } => unreachable!(),
                AuthorityCommand::Shutdown { epoch } if epoch == self.controllers.epoch => {
                    self.controllers.authority_closed = true;
                    break;
                }
                AuthorityCommand::Gui {
                    command:
                        CompositorCommand::Lock {
                            epoch,
                            instance,
                            expires_monotonic_ms,
                        },
                } if epoch == self.controllers.epoch => {
                    self.lock(instance, expires_monotonic_ms)?;
                }
                AuthorityCommand::Gui {
                    command: CompositorCommand::Lock { .. },
                } => return Err(Error::Identity),
                AuthorityCommand::Gui {
                    command:
                        CompositorCommand::Unlock {
                            epoch,
                            instance,
                            expires_monotonic_ms,
                        },
                } if epoch == self.controllers.epoch => {
                    self.unlock(instance, expires_monotonic_ms)?;
                }
                AuthorityCommand::Gui {
                    command: CompositorCommand::Unlock { .. },
                } => return Err(Error::Identity),
                AuthorityCommand::Gui { command } => {
                    let descriptors: Vec<_> = packet.descriptors.iter().map(AsFd::as_fd).collect();
                    self.control
                        .send(&command, &descriptors, self.controllers.live_io_deadline()?)
                        .map_err(|error| {
                            io_timeout(error, "timed out forwarding compositor command")
                        })?;
                }
                AuthorityCommand::Launch {
                    epoch,
                    request,
                    expires_monotonic_ms,
                    target,
                    uri,
                    from_dock,
                    owner_selected,
                } if epoch == self.controllers.epoch => {
                    self.launch(
                        request,
                        expires_monotonic_ms,
                        DesktopProcess::App {
                            target,
                            uri,
                            owner_selected,
                        },
                        from_dock,
                    )?;
                }
                AuthorityCommand::LaunchNative {
                    epoch,
                    request,
                    expires_monotonic_ms,
                    desktop_id,
                } if epoch == self.controllers.epoch => {
                    self.launch(
                        request,
                        expires_monotonic_ms,
                        DesktopProcess::Native(desktop_id),
                        false,
                    )?;
                }
                AuthorityCommand::ShowAgent {
                    epoch,
                    request,
                    expires_monotonic_ms,
                } if epoch == self.controllers.epoch => {
                    self.launch(request, expires_monotonic_ms, DesktopProcess::Agent, false)?;
                }
                _ => {
                    return Err(Error::Protocol(
                        "unexpected running display authority message",
                    ));
                }
            }
        }
        Ok(())
    }

    fn launch(
        &mut self,
        request: yuos_display_control::InstanceId,
        expires: u64,
        process: DesktopProcess,
        from_dock: bool,
    ) -> Result<(), Error> {
        let now = monotonic_ms()?;
        let app_id = match &process {
            DesktopProcess::App { target, .. } => Some(target.app_id.clone()),
            _ => None,
        };
        let submitted = if !self.display.is_empty()
            && !matches!(&process, DesktopProcess::App { target, .. } if target.app_id == SHELL_APP)
            && !(self.locker.is_some() && matches!(&process, DesktopProcess::Native(_)))
            && expires > now
            && expires <= now.saturating_add(2000)
        {
            if (from_dock || app_id.as_deref() == Some("yuos-settings"))
                && app_id.is_some()
                && self.launchers.iter().any(|(id, _)| id == &app_id)
            {
                true
            } else if self.launchers.len() < MAX_APP_LAUNCHERS {
                match spawn_desktop_process(
                    &self.controllers,
                    &self.containment,
                    &self.display,
                    process,
                ) {
                    Ok(child) => {
                        self.launchers.push((app_id, track_child(child)?));
                        true
                    }
                    Err(error) => {
                        log_failure(c"desktop launcher refused: %s", &error);
                        false
                    }
                }
            } else {
                false
            }
        } else {
            false
        };
        self.reply_authority(&AuthorityReply::Launch {
            epoch: self.controllers.epoch,
            request,
            submitted,
        })
    }

    fn reply_authority(&mut self, reply: &AuthorityReply) -> Result<(), Error> {
        if !self.controllers.authority_closed {
            let deadline = self.controllers.live_io_deadline()?;
            if self
                .controllers
                .authority
                .send(reply, &[], deadline)
                .is_err()
            {
                self.controllers.authority_closed = true;
            }
        }
        Ok(())
    }

    fn lock(
        &mut self,
        instance: yuos_display_control::InstanceId,
        expires: u64,
    ) -> Result<(), Error> {
        let now = monotonic_ms()?;
        let epoch = self.controllers.epoch;
        let failure = if expires <= now || expires > now.saturating_add(LOCK_START_MS) {
            GuiRefusal::Expired
        } else if self.display.is_empty() || self.locker.is_some() {
            GuiRefusal::Unavailable
        } else {
            match Locker::spawn(
                instance,
                expires,
                self.controllers.login.owner_uid,
                self.containment.compositor_membership().as_fd(),
            ) {
                Ok((locker, compositor_fd)) => {
                    self.locker = Some(locker);
                    self.locker_request = Some(instance);
                    return self.control.send(
                        &CompositorCommand::Locker {
                            epoch,
                            instance,
                            expires_monotonic_ms: expires,
                        },
                        &[compositor_fd.as_fd()],
                        self.controllers.live_io_deadline()?,
                    );
                }
                Err(error) => {
                    log_failure(
                        c"native locker refused before display admission: %s",
                        &error,
                    );
                    GuiRefusal::Unavailable
                }
            }
        };
        self.reply_authority(&AuthorityReply::Gui {
            reply: CompositorReply::Rejected {
                epoch,
                instance,
                reason: failure,
            },
        })
    }

    fn unlock(
        &mut self,
        instance: yuos_display_control::InstanceId,
        expires: u64,
    ) -> Result<(), Error> {
        let now = monotonic_ms()?;
        let epoch = self.controllers.epoch;
        if expires <= now || expires > now.saturating_add(LOCK_START_MS) {
            return self.reply_authority(&AuthorityReply::Gui {
                reply: CompositorReply::Rejected {
                    epoch,
                    instance,
                    reason: GuiRefusal::Expired,
                },
            });
        }
        if !matches!(self.sleep_state, SleepState::Awake) || !self.on_screen() {
            return self.reply_authority(&AuthorityReply::Gui {
                reply: CompositorReply::Rejected {
                    epoch,
                    instance,
                    reason: GuiRefusal::Unavailable,
                },
            });
        }
        let Some(locker) = self.locker.as_mut() else {
            // Already unlocked — sync logind and confirm immediately.
            let _ = Command::new("/usr/bin/loginctl")
                .args([
                    "unlock-session",
                    &self.controllers.login.session_id.to_string(),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            return self.reply_authority(&AuthorityReply::Gui {
                reply: CompositorReply::Unlocked { epoch, instance },
            });
        };
        if !locker.request_unlock(instance)? {
            return self.reply_authority(&AuthorityReply::Gui {
                reply: CompositorReply::Rejected {
                    epoch,
                    instance,
                    reason: GuiRefusal::Unavailable,
                },
            });
        }
        Ok(())
    }

    fn on_screen(&self) -> bool {
        self.session.as_ref().is_none_or(SessionWatcher::on_screen)
    }

    /// Whether nothing of the desktop can be seen or used without a password.
    /// Off screen, an admitted locker covers the display before it can return.
    fn secured(&self) -> bool {
        self.locker.as_ref().is_some_and(|locker| {
            !locker.has_pending_unlock()
                && (locker.is_locked() || (locker.is_admitted() && !self.on_screen()))
        })
    }

    fn poll_locker(&mut self) -> Result<(), Error> {
        if !self.on_screen() {
            if let Some(locker) = self.locker.as_mut().filter(|locker| locker.is_admitted()) {
                locker.defer()?;
            }
        }
        let Some((instance, status)) = self
            .locker
            .as_mut()
            .map(|locker| -> Result<_, Error> { Ok((locker.instance, locker.poll()?)) })
            .transpose()?
        else {
            return Ok(());
        };
        match status {
            LockStatus::Waiting => {}
            LockStatus::Locked => {
                if self.locker_request.take().is_some() {
                    self.reply_authority(&AuthorityReply::Gui {
                        reply: CompositorReply::Locked {
                            epoch: self.controllers.epoch,
                            instance,
                        },
                    })?;
                }
            }
            LockStatus::Lost => {
                eprintln!("the lock screen ended while locked; starting it again");
                self.locker.take();
                // The compositor drops the old connection first.
                std::thread::sleep(Duration::from_millis(100));
                self.start_lock(Instant::now() + Duration::from_millis(LOCK_START_MS))?;
            }
            LockStatus::Unlocked => {
                let pending_unlock = self.locker.as_mut().and_then(Locker::take_pending_unlock);
                self.locker.take();
                self.locker_request = None;
                if let Some(unlock_instance) = pending_unlock {
                    let _ = Command::new("/usr/bin/loginctl")
                        .args([
                            "unlock-session",
                            &self.controllers.login.session_id.to_string(),
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                    if !self.controllers.authority_closed
                        && self
                            .controllers
                            .authority
                            .send(
                                &AuthorityReply::Gui {
                                    reply: CompositorReply::Unlocked {
                                        epoch: self.controllers.epoch,
                                        instance: unlock_instance,
                                    },
                                },
                                &[],
                                self.controllers.live_io_deadline()?,
                            )
                            .is_err()
                    {
                        self.controllers.authority_closed = true;
                    }
                }
            }
        }
        Ok(())
    }

    fn ensure_sleep_locked(&mut self) -> Result<(), Error> {
        let SleepState::Preparing(deadline) = self.sleep_state else {
            return Ok(());
        };
        if Instant::now() >= deadline {
            return Err(Error::Protocol("native lock did not complete before sleep"));
        }
        if self.secured() {
            self.sleep.as_mut().ok_or(Error::Identity)?.acknowledge()?;
            self.sleep_state = SleepState::WaitingForResume;
            return Ok(());
        }
        self.start_lock(deadline)
    }

    fn start_lock(&mut self, deadline: Instant) -> Result<(), Error> {
        if self.locker.is_some() {
            return Ok(());
        }
        let instance = InstanceId::random()?;
        let lock_window = deadline.saturating_duration_since(Instant::now());
        let expires = monotonic_ms()?.saturating_add(lock_window.as_millis() as u64);
        let (locker, compositor_fd) = Locker::spawn(
            instance,
            expires,
            self.controllers.login.owner_uid,
            self.containment.compositor_membership().as_fd(),
        )?;
        self.locker = Some(locker);
        self.locker_request = None;
        self.control.send(
            &CompositorCommand::Locker {
                epoch: self.controllers.epoch,
                instance,
                expires_monotonic_ms: expires,
            },
            &[compositor_fd.as_fd()],
            deadline,
        )?;
        Ok(())
    }

    fn watch(&mut self) -> Result<(), Error> {
        loop {
            let requested = match &mut self.session {
                Some(session) => session.take_lock_request()?,
                None => false,
            };
            // A desktop that leaves the screen must not come back unlocked.
            if requested || !self.on_screen() {
                self.start_lock(Instant::now() + Duration::from_millis(LOCK_START_MS))?;
            }
            if let Some(sleep) = &mut self.sleep {
                while let Some(event) = sleep.take_event()? {
                    self.sleep_state = match event {
                        SleepEvent::Prepare => SleepState::Preparing(
                            Instant::now()
                                + sleep
                                    .lock_window()
                                    .min(Duration::from_millis(LOCK_START_MS)),
                        ),
                        SleepEvent::Resume => SleepState::Awake,
                    };
                }
            }
            if pidfd_exited(self.compositor_pidfd.as_fd())? {
                return Err(Error::Protocol("compositor exited during the login"));
            }
            self.poll_locker()?;
            self.ensure_sleep_locked()?;
            self.poll_authority()?;
            self.controllers.assert_live()?;
            for _ in 0..32 {
                if !self.control.readable()? {
                    break;
                }
                let packet = self
                    .control
                    .receive::<CompositorReply>(
                        &self.compositor_identity,
                        self.controllers.live_io_deadline()?,
                    )
                    .map_err(|error| io_timeout(error, "timed out receiving compositor reply"))?;
                match packet.message {
                    CompositorReply::LockerReady { epoch, instance } => {
                        let locker = self
                            .locker
                            .as_mut()
                            .filter(|locker| {
                                locker.instance == instance && epoch == self.controllers.epoch
                            })
                            .ok_or(Error::Identity)?;
                        locker.admit()?;
                        continue;
                    }
                    CompositorReply::Rejected { instance, .. }
                        if self
                            .locker
                            .as_ref()
                            .is_some_and(|locker| locker.instance == instance) =>
                    {
                        return Err(Error::Protocol("compositor refused the native locker"));
                    }
                    _ => {}
                }
                if !matches!(
                    packet.message,
                    CompositorReply::CreatorReady { .. }
                        | CompositorReply::Refreshed { .. }
                        | CompositorReply::SelectionSet { .. }
                        | CompositorReply::DesktopResult { .. }
                        | CompositorReply::DesktopChanged { .. }
                        | CompositorReply::Retired { .. }
                        | CompositorReply::InstanceEnded { .. }
                        | CompositorReply::Rejected { .. }
                ) {
                    return Err(Error::Protocol("unexpected running compositor response"));
                }
                self.poll_locker()?;
                if !self.controllers.authority_closed {
                    let descriptors: Vec<_> = packet.descriptors.iter().map(AsFd::as_fd).collect();
                    if self
                        .controllers
                        .authority
                        .send(
                            &AuthorityReply::Gui {
                                reply: packet.message,
                            },
                            &descriptors,
                            self.controllers.live_io_deadline()?,
                        )
                        .is_err()
                    {
                        self.controllers.authority_closed = true;
                    }
                }
            }
            self.poll_locker()?;
            if self.controllers.pam.readable()? {
                match self.controllers.pam.receive::<PamCommand>(
                    &self.controllers.parent,
                    self.controllers.live_io_deadline()?,
                ) {
                    Ok(packet) => match packet.message {
                        PamCommand::Close { epoch } if epoch == self.controllers.epoch => {
                            return Ok(());
                        }
                        _ => {
                            return Err(Error::Protocol(
                                "unexpected PAM display lifecycle message",
                            ));
                        }
                    },
                    Err(Error::Timeout) => {}
                    Err(error) => return Err(error),
                }
            }
            self.prune_subscribers();
            self.accept_subscriber()?;
            if let Some(status) = self
                .shell
                .as_mut()
                .map(|(_, child)| child.child.try_wait())
                .transpose()?
                .flatten()
            {
                let (subscriber, _) = self.shell.take().ok_or(Error::Identity)?;
                let logged_out = status.code() == Some(SHELL_LOGGED_OUT);
                if !logged_out
                    && !pidfd_exited(self.compositor_pidfd.as_fd())?
                    && self.controllers.assert_live().is_ok()
                {
                    if let Ok(child) = spawn_desktop_process(
                        &self.controllers,
                        &self.containment,
                        &self.display,
                        DesktopProcess::Shell,
                    ) {
                        self.shell = Some((subscriber, track_child(child)?));
                        continue;
                    }
                }
                let finished = logged_out || status.success();
                if !finished {
                    if let Ok(reason) = std::ffi::CString::new(status.to_string()) {
                        unsafe {
                            libc::syslog(
                                libc::LOG_DAEMON | libc::LOG_ERR,
                                c"system desktop shell exited: %s".as_ptr(),
                                reason.as_ptr(),
                            );
                        }
                    }
                }
                self.shell_result(&subscriber, finished);
            }
            let mut index = 0;
            while index < self.launchers.len() {
                if self.launchers[index].1.child.try_wait()?.is_some() {
                    self.launchers.swap_remove(index).1.child.wait()?;
                } else {
                    index += 1;
                }
            }
            self.poll_locker()?;
            self.ensure_sleep_locked()?;
            let secured = self.secured();
            if let Some(session) = &mut self.session {
                session.report_locked(secured);
            }
            self.wait_for_activity(None)?;
        }
    }

    fn wait_for_activity(&self, startup: Option<Instant>) -> Result<(), Error> {
        let mut descriptors = Vec::new();
        let mut add = |fd| {
            descriptors.push(libc::pollfd {
                fd,
                events: libc::POLLIN | libc::POLLERR | libc::POLLHUP,
                revents: 0,
            });
        };
        add(self.controllers.parent_pidfd.as_raw_fd());
        if startup.is_none() {
            add(self.controllers.pam.as_fd().as_raw_fd());
            if let Some(session) = &self.session {
                add(session.as_fd().as_raw_fd());
            }
            if let Some(sleep) = &self.sleep {
                add(sleep.as_fd().as_raw_fd());
            }
        }
        if !self.controllers.authority_closed {
            add(self.controllers.broker_pidfd.as_raw_fd());
            add(self.controllers.authority.as_fd().as_raw_fd());
        }
        add(self.control.as_fd().as_raw_fd());
        add(self.compositor_pidfd.as_raw_fd());
        if let Some(listener) = &self.listener {
            add(listener.as_fd().as_raw_fd());
        }
        for subscriber in &self.subscribers {
            add(subscriber.connection.as_fd().as_raw_fd());
            add(subscriber.pidfd.as_raw_fd());
        }
        if let Some((_, shell)) = &self.shell {
            add(shell.pidfd.as_raw_fd());
        }
        for (_, launcher) in &self.launchers {
            add(launcher.pidfd.as_raw_fd());
        }
        if let Some(locker) = &self.locker {
            add(locker.pidfd().as_raw_fd());
            if let Some(readiness) = locker.readiness_fd() {
                add(readiness.as_raw_fd());
            }
        }
        let remaining_ms = |deadline: Instant| {
            let nanos = deadline
                .saturating_duration_since(Instant::now())
                .as_nanos();
            nanos.div_ceil(1_000_000) as u64
        };
        let mut timeout_ms = startup.map(remaining_ms);
        if self.controllers.authority_closed && startup.is_none() {
            let remaining = self
                .last_reconnect
                .map(|last| Duration::from_millis(200).saturating_sub(last.elapsed()))
                .unwrap_or_default()
                .as_millis() as u64;
            timeout_ms = Some(remaining);
        }
        if let Some(locker) = &self.locker {
            if !locker.is_locked() && !self.secured() {
                let remaining = locker.remaining_ms()?;
                timeout_ms = Some(timeout_ms.map_or(remaining, |current| current.min(remaining)));
            }
        }
        if let SleepState::Preparing(deadline) = self.sleep_state {
            let remaining = remaining_ms(deadline);
            timeout_ms = Some(timeout_ms.map_or(remaining, |current| current.min(remaining)));
        }
        let timeout = timeout_ms
            .map(|millis| i32::try_from(millis).unwrap_or(i32::MAX))
            .unwrap_or(-1);
        let result = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                descriptors.len() as libc::nfds_t,
                timeout,
            )
        };
        if result < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        }
        Ok(())
    }

    fn accept_subscriber(&mut self) -> Result<(), Error> {
        let Some(connection) = self.listener.as_ref().ok_or(Error::Closed)?.accept()? else {
            return Ok(());
        };
        let admission = (|| {
            let packet = connection.receive_first::<SessionRequest>(
                self.controllers.login.owner_uid,
                Instant::now() + Duration::from_millis(100),
            )?;
            if KernelLogin::of(&packet.sender)? != self.controllers.login {
                return Err(Error::Identity);
            }
            if !matches!(packet.message, SessionRequest::Subscribe {}) {
                return Err(Error::Protocol("expected display subscription"));
            }
            if self.subscribers.len() >= MAX_SUBSCRIBERS {
                return Err(Error::Protocol("display subscriber capacity exceeded"));
            }
            let pidfd = packet.sender.pidfd()?;
            connection.send(
                &SessionEvent::Ready {
                    epoch: self.controllers.epoch,
                    wayland_display: self.display.clone(),
                },
                &[],
                Instant::now() + TICK,
            )?;
            Ok((packet.sender, pidfd))
        })();
        match admission {
            Ok((process, pidfd)) => self.subscribers.push(Subscriber {
                connection,
                process,
                pidfd,
            }),
            Err(error) => eprintln!("display session subscription refused: {error}"),
        }
        Ok(())
    }

    fn prune_subscribers(&mut self) {
        let subscribers = std::mem::take(&mut self.subscribers);
        for subscriber in subscribers {
            let live = (|| {
                if pidfd_exited(subscriber.pidfd.as_fd())? {
                    return Ok(false);
                }
                if !subscriber.connection.readable()? {
                    return Ok(true);
                }
                match subscriber
                    .connection
                    .receive::<SessionRequest>(&subscriber.process, Instant::now() + TICK)
                {
                    Err(Error::Closed) => Ok(false),
                    Err(Error::Timeout) => Ok(true),
                    Ok(packet) if matches!(packet.message, SessionRequest::StartShell {}) => {
                        self.start_shell(&subscriber)?;
                        Ok(true)
                    }
                    Ok(_) => Err(Error::Protocol("duplicate display subscription")),
                    Err(error) => Err(error),
                }
            })();
            match live {
                Ok(true) => self.subscribers.push(subscriber),
                Ok(false) => {}
                Err(error) => eprintln!("display session subscription retired: {error}"),
            }
        }
    }

    fn start_shell(&mut self, subscriber: &Subscriber) -> Result<(), Error> {
        const CLIENT: &str = "/usr/local/bin/yuos-display-session";
        self.controllers.assert_live()?;
        if self.shell_started
            || parent_pid(&subscriber.process)? != self.controllers.parent.pid()
            || std::fs::read_link(format!("/proc/{}/exe", subscriber.process.pid()))?
                != Path::new(CLIENT)
        {
            return Err(Error::Protocol(
                "system desktop shell startup is reserved for the login client",
            ));
        }
        containment::protected_executable(CLIENT)?;
        self.shell_started = true;
        match spawn_desktop_process(
            &self.controllers,
            &self.containment,
            &self.display,
            DesktopProcess::Shell,
        ) {
            Ok(child) => {
                self.shell = Some((subscriber.process.clone(), track_child(child)?));
            }
            Err(error) => {
                log_failure(c"system desktop shell launcher refused: %s", &error);
                subscriber.connection.send(
                    &SessionEvent::ShellExited {
                        epoch: self.controllers.epoch,
                        success: false,
                    },
                    &[],
                    Instant::now() + CONTROL_IO,
                )?;
            }
        }
        Ok(())
    }

    fn shell_result(&self, process: &ProcessIdentity, success: bool) {
        if let Some(subscriber) = self
            .subscribers
            .iter()
            .find(|peer| &peer.process == process)
        {
            if let Err(error) = subscriber.connection.send(
                &SessionEvent::ShellExited {
                    epoch: self.controllers.epoch,
                    success,
                },
                &[],
                Instant::now() + CONTROL_IO,
            ) {
                eprintln!("desktop shell exit notification failed: {error}");
            }
        }
    }

    fn retire(&mut self, pam_closed: bool) -> Result<(), Error> {
        let started = Instant::now();
        let work_deadline = started + STOP;
        let deadline = started + HOST_RETIRE_TIMEOUT;
        if let Some(listener) = self.listener.take() {
            listener.close()?;
        }
        let shutdown = self.control.send(
            &CompositorCommand::Shutdown {
                epoch: self.controllers.epoch,
            },
            &[],
            work_deadline,
        );
        if let Err(error) = shutdown {
            eprintln!("display control unavailable at retirement: {error}");
        } else if pam_closed {
            let graceful = (Instant::now() + Duration::from_secs(1)).min(work_deadline);
            while !pidfd_exited(self.compositor_pidfd.as_fd())? && Instant::now() < graceful {
                std::thread::sleep(TICK);
            }
        }
        self.containment.retire(work_deadline)?;
        if !pidfd_exited(self.compositor_pidfd.as_fd())? {
            return Err(Error::Protocol(
                "compositor remains alive after workload retirement",
            ));
        }
        self.compositor.wait()?;
        for (_, mut launcher) in self.launchers.drain(..) {
            launcher.child.wait()?;
        }
        if let Some((_, mut shell)) = self.shell.take() {
            shell.child.wait()?;
        }
        if let Some(locker) = self.locker.take() {
            locker.reap()?;
        }
        for subscriber in self.subscribers.drain(..) {
            if pidfd_exited(subscriber.pidfd.as_fd())? {
                continue;
            }
            if let Err(error) = subscriber.connection.send(
                &SessionEvent::Ended {
                    epoch: self.controllers.epoch,
                },
                &[],
                Instant::now() + TICK,
            ) {
                eprintln!("display session end notification failed: {error}");
            }
        }
        if !self.controllers.authority_closed {
            if self
                .controllers
                .authority
                .send(
                    &AuthorityReply::Retired {
                        epoch: self.controllers.epoch,
                    },
                    &[],
                    deadline,
                )
                .is_ok()
            {
                let _ = self.controllers.wait_authority(true, deadline);
            } else {
                self.controllers.authority_closed = true;
            }
        }
        if pam_closed {
            self.controllers.pam.send(
                &PamReply::Retired {
                    epoch: self.controllers.epoch,
                },
                &[],
                deadline,
            )?;
            let finished = self
                .controllers
                .pam
                .receive::<PamCommand>(&self.controllers.parent, deadline)?;
            if !matches!(finished.message, PamCommand::Finished { epoch }
                if epoch == self.controllers.epoch)
            {
                return Err(Error::Protocol(
                    "PAM did not acknowledge checked retirement",
                ));
            }
            self.containment.remove_empty_workload()?;
            if let Err(error) = self.containment.restore_empty_login() {
                eprintln!("display login leaf remains logind-owned: {error}");
            }
        }
        Ok(())
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Err(error) = self.containment.retire(Instant::now() + STOP) {
            eprintln!("display supervisor emergency containment failed: {error}");
        }
        if let Ok(true) = pidfd_exited(self.compositor_pidfd.as_fd()) {
            if let Err(error) = self.compositor.wait() {
                eprintln!("display compositor reap failed: {error}");
            }
        }
    }
}

pub fn run() -> Result<(), Error> {
    let controllers = Controllers::receive()?;
    let mut supervisor = Supervisor::start(controllers)?;
    let outcome = supervisor.watch();
    if let Err(error) = &outcome {
        log_failure(c"authenticated display lost: %s", error);
    }
    let retirement = supervisor.retire(outcome.is_ok());
    if let Err(error) = &retirement {
        log_failure(c"authenticated display retirement failed: %s", error);
    }
    match (outcome, retirement) {
        (_, Err(error)) => Err(error),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn log_failure(format: &std::ffi::CStr, error: &Error) {
    if let Ok(reason) = std::ffi::CString::new(error.to_string()) {
        // The compositor owns the VT, so terminal diagnostics can be lost at logout.
        unsafe {
            libc::syslog(
                libc::LOG_DAEMON | libc::LOG_ERR,
                format.as_ptr(),
                reason.as_ptr(),
            );
        }
    }
}

fn io_timeout(error: Error, phase: &'static str) -> Error {
    match error {
        Error::Timeout => Error::Protocol(phase),
        other => other,
    }
}

enum DesktopProcess {
    Shell,
    App {
        target: LaunchTarget,
        uri: Option<String>,
        owner_selected: bool,
    },
    Native(String),
    Agent,
}

/// Whether this login runs on a remote desktop seat (`yuos-remote-desktop`
/// gives each remote session its own `seat-yuos-rdp-*` virtual display). The
/// host shares the login's audit session, which names its logind session.
fn remote_seat() -> bool {
    std::fs::read_to_string("/proc/self/sessionid")
        .and_then(|session| std::fs::read_to_string(format!("/run/systemd/sessions/{}", session.trim())))
        .is_ok_and(|state| state.lines().any(|line| line.starts_with("SEAT=seat-yuos-rdp-")))
}

fn discover_hyprland_signature(runtime: &str) -> Option<String> {
    let mut newest: Option<(std::time::SystemTime, String)> = None;
    for base in [format!("{runtime}/hypr"), "/tmp/hypr".to_string()] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let sock = entry.path().join(".socket.sock");
            let Ok(meta) = std::fs::metadata(&sock) else {
                continue;
            };
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            if newest.as_ref().is_none_or(|(best, _)| mtime > *best) {
                newest = Some((mtime, entry.file_name().to_string_lossy().into_owned()));
            }
        }
    }
    newest.map(|(_, sig)| sig)
}

/// Whether Yu OS signed this App. Any other App starts in its sandbox, through `yu`.
fn signed_by_yu_os(publisher: &str) -> bool {
    let Ok(entries) = std::fs::read_dir("/usr/lib/yuos/trust/publishers.d") else {
        return false;
    };
    entries
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path()).ok())
        .filter_map(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .any(|root| {
            root["keys"]
                .as_array()
                .is_some_and(|keys| {
                    keys.iter()
                        .any(|key| key["key_id"] == publisher && key["status"] == "active")
                })
        })
}

fn spawn_desktop_process(
    controllers: &Controllers,
    containment: &Containment,
    display: &str,
    process: DesktopProcess,
) -> Result<Child, Error> {
    const YU: &str = "/usr/local/bin/yu";
    const AGENT: &str = "/usr/local/bin/yuos-agent-ui";
    const BROWSER: &str = "/usr/lib/yuos/apps/yuos-browser/bin/yuos-browser";
    const HELIUM_OPT: &str = "/opt/helium/helium";
    const HELIUM_BIN: &str = "/usr/bin/helium";
    const TERM_APP: &str = "/usr/lib/yuos/apps/yuos-term/bin/yuos-term";
    const TERM_BIN: &str = "/usr/bin/yuos-term";
    const SHELL_BIN: &str = "/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell";
    let resolved_helium = [HELIUM_OPT, HELIUM_BIN].into_iter().find_map(|p| {
        std::fs::canonicalize(p)
            .ok()
            .and_then(|c| c.into_os_string().into_string().ok())
    });
    let direct_helium = matches!(
        &process,
        DesktopProcess::Native(id)
            if matches!(
                id.as_str(),
                "helium" | "helium.desktop" | "helium-browser" | "com.yuos.Browser" | "com.yuos.Browser.desktop"
            ) && resolved_helium.is_some()
    );
    let direct_app_bin = match &process {
        DesktopProcess::App { target, .. }
            if signed_by_yu_os(&target.publisher)
                && !matches!(target.app_id.as_str(), "yuos-browser" | "yuos-term") =>
        {
            let candidate = format!("/usr/lib/yuos/apps/{}/bin/{}", target.app_id, target.app_id);
            Path::new(&candidate).is_file().then_some(candidate)
        }
        _ => None,
    };
    let executable = match &process {
        DesktopProcess::App { target, .. } if target.app_id == "yuos-browser" => {
            if Path::new(BROWSER).is_file() {
                BROWSER
            } else {
                resolved_helium.as_deref().unwrap_or(HELIUM_OPT)
            }
        }
        DesktopProcess::App { target, .. } if target.app_id == "yuos-term" => {
            if Path::new(TERM_APP).is_file() {
                TERM_APP
            } else {
                TERM_BIN
            }
        }
        DesktopProcess::App { .. } if direct_app_bin.is_some() => {
            direct_app_bin.as_deref().unwrap_or(YU)
        }
        DesktopProcess::Shell if Path::new(SHELL_BIN).is_file() => SHELL_BIN,
        DesktopProcess::Native(_) if direct_helium => {
            resolved_helium.as_deref().unwrap_or(HELIUM_OPT)
        }
        DesktopProcess::Native(_) => "/usr/bin/gtk4-launch",
        DesktopProcess::Agent => AGENT,
        _ => YU,
    };
    containment::protected_executable(executable)?;
    let uid = controllers.login.owner_uid;
    let (gid, name, home) = containment::account(uid)?;
    let username = name.to_str().map_err(|_| Error::Identity)?;
    let runtime = format!("/run/user/{uid}");
    let is_core_process = matches!(&process, DesktopProcess::Shell | DesktopProcess::Agent);
    let membership = if is_core_process {
        containment.desktop_membership().as_raw_fd()
    } else {
        containment.apps_membership().as_raw_fd()
    };
    let oom_adj: &'static [u8] = if is_core_process { b"-900" } else { b"200" };
    let parent = unsafe { libc::getpid() };
    let mut create_app_data_dir: Option<std::path::PathBuf> = None;
    let desktop_data_dirs = |share_dir: &Path| -> String {
        let mut dirs = Vec::new();
        if share_dir.is_dir() {
            dirs.push(share_dir.display().to_string());
        }
        dirs.push(home.join(".local/share/flatpak/exports/share").display().to_string());
        dirs.push("/var/lib/flatpak/exports/share".to_string());
        dirs.push("/usr/local/share".to_string());
        dirs.push("/usr/share".to_string());
        dirs.join(":")
    };
    let owner_home_for_pre_exec = home.clone();
    let take_pending_browser_url = |home: &Path| -> Option<String> {
        let base = home.join(".local/share/yuos/apps/desktop-shell");
        let mut found = None;
        for candidate in [
            base.join("pending-browser-url.txt"),
            base.join("desktop-shell/pending-browser-url.txt"),
        ] {
            if let Ok(raw) = std::fs::read_to_string(&candidate) {
                let _ = std::fs::remove_file(&candidate);
                let trimmed = raw.trim().to_string();
                if trimmed.starts_with("https://github.com/YuOS-Labs/Yu-OS/issues/new?") {
                    found = Some(trimmed);
                }
            }
        }
        found
    };
    let mut command = Command::new(executable);
    let launch_uri = match &process {
        DesktopProcess::App { uri, .. } => uri.clone(),
        _ => None,
    };
    let app_language = match &process {
        DesktopProcess::App { target, .. } => {
            yuos_display_control::locale::app_language(&home, &target.app_id)
        }
        _ => None,
    };
    command
        .env_clear()
        .envs(controllers.locale.iter())
        .envs(app_language.map(|language| ("LANGUAGE", language)))
        .env("HOME", &home)
        .env("USER", username)
        .env("LOGNAME", username)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("PYTHONPATH", "/usr/lib/yuos/python")
        .env("YUOS_APPS_DIR", "/usr/lib/yuos/apps")
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("WAYLAND_DISPLAY", display)
        .env("XDG_SESSION_TYPE", "wayland")
        .env("XDG_CURRENT_DESKTOP", DESKTOP_NAMES)
        .env("DESKTOP_SESSION", DESKTOP_SESSION)
        .env("BROWSER", "/usr/local/bin/yuos-open-browser")
        .env("GTK_IM_MODULE", "fcitx")
        .env("QT_IM_MODULE", "fcitx")
        .env("XMODIFIERS", "@im=fcitx")
        .env("SDL_IM_MODULE", "fcitx")
        .env("CRAFT_TITLEBAR", "system")
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if let Some(sig) = discover_hyprland_signature(&runtime) {
        command.env("HYPRLAND_INSTANCE_SIGNATURE", sig);
    }
    let is_shell = match &process {
        DesktopProcess::Shell => true,
        DesktopProcess::App { target, .. } => target.app_id == SHELL_APP,
        _ => false,
    };
    if !is_shell {
        // Yu OS's file picker for GTK and Qt, as in `desktop-session.env`. The Shell draws that
        // picker and keeps its own Qt theme.
        command
            .env("GTK_USE_PORTAL", "1")
            .env("QT_QPA_PLATFORMTHEME", "xdgdesktopportal");
    }
    if remote_seat() {
        // The remote desktop's virtual display has no GPU render node; Mesa's
        // hardware probing (zink's Vulkan device selection) crashes there.
        command.env("LIBGL_ALWAYS_SOFTWARE", "1").env("NODEVICE_SELECT", "1");
    }
    match process {
        DesktopProcess::App { target, .. } if target.app_id == "yuos-browser" => {
            command.arg("--gui").env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={runtime}/bus"),
            );
            let ext_dir = Path::new("/usr/share/yuos/extensions/yuos-agent-browser");
            if ext_dir.join("manifest.json").is_file() {
                command.arg(format!("--load-extension={}", ext_dir.display()));
            }
            if let Some(url) = take_pending_browser_url(&home) {
                command.arg(url);
            }
        }
        DesktopProcess::App { target, .. } if target.app_id == "yuos-term" => {
            command
                .env("SHELL", "/bin/bash")
                .env("TERM", "xterm-256color")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={runtime}/bus"),
                );
        }
        DesktopProcess::App { target, .. } if direct_app_bin.is_some() => {
            let app_data_dir = home.join(".local/share/yuos/apps").join(&target.app_id);
            let resources_dir =
                std::path::PathBuf::from(format!("/usr/lib/yuos/apps/{}/resources", target.app_id));
            let xdg_data_dirs = desktop_data_dirs(&resources_dir.join("usr/share"));
            command
                .arg("--gui")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={runtime}/bus"),
                )
                .env("YUOS_PERMS_MODE", "permissive")
                .env("YUOS_APP_ID", &target.app_id)
                .env(
                    "YUOS_APP_MANIFEST",
                    format!("/usr/lib/yuos/apps/{}/app.json", target.app_id),
                )
                .env("YUOS_APP_GUI", "1")
                .env("YUOS_APP_OPTIONAL_NEEDS_UNGRANTED_JSON", "[]")
                .env("YUOS_COMMAND", "--gui")
                .env("YUOS_ARGS_JSON", "[]")
                .env("YUOS_SESSION", format!("host-{}", target.app_id))
                .env("YUOS_DATA_DIR", &app_data_dir)
                .env("YUOS_OWNER_HOME", &home)
                .env("YUOS_USER_CONFIG_DIR", home.join(".config/yuos"))
                .env(
                    "YUOS_CREDENTIALS_DIR",
                    home.join(".local/share/yuos/credentials"),
                )
                .env("XDG_DATA_DIRS", xdg_data_dirs)
                .stdout(std::io::stderr().as_fd().try_clone_to_owned()?);
            if resources_dir.is_dir() {
                command.env("YUOS_APP_RESOURCE_DIR", &resources_dir);
            }
            create_app_data_dir = Some(app_data_dir);
        }
        DesktopProcess::App {
            target,
            owner_selected,
            ..
        } => {
            if owner_selected {
                command.arg0(OWNER_MENU_YU_ARG0);
            }
            command
                .args(["app", &target.app_id, "--gui"])
                .env(MENU_LAUNCH_DIGEST, target.digest)
                .env(MENU_LAUNCH_PUBLISHER, target.publisher)
                .stdout(std::io::stderr().as_fd().try_clone_to_owned()?);
        }
        DesktopProcess::Shell if Path::new(SHELL_BIN).is_file() => {
            let app_data_dir = home.join(".local/share/yuos/apps/desktop-shell");
            let resources_dir = std::path::PathBuf::from("/usr/lib/yuos/system-desktop/resources");
            let xdg_data_dirs = desktop_data_dirs(&resources_dir.join("usr/share"));
            command
                .arg("--gui")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={runtime}/bus"),
                )
                .env("YUOS_PERMS_MODE", "permissive")
                // The owner's Python packages must not run with the desktop's screen access.
                .env("PYTHONNOUSERSITE", "1")
                .env("YUOS_APP_ID", "desktop-shell")
                .env("YUOS_APP_GUI", "1")
                .env("YUOS_APP_OPTIONAL_NEEDS_UNGRANTED_JSON", "[]")
                .env("YUOS_COMMAND", "--gui")
                .env("YUOS_ARGS_JSON", "[]")
                .env("YUOS_SESSION", "host-desktop-shell")
                .env("YUOS_DATA_DIR", &app_data_dir)
                .env("YUOS_OWNER_HOME", &home)
                .env("YUOS_USER_CONFIG_DIR", home.join(".config/yuos"))
                .env(
                    "YUOS_CREDENTIALS_DIR",
                    home.join(".local/share/yuos/credentials"),
                )
                .env("YUOS_APP_RESOURCE_DIR", &resources_dir)
                .env("XDG_DATA_DIRS", xdg_data_dirs)
                .stdout(std::io::stderr().as_fd().try_clone_to_owned()?);
            create_app_data_dir = Some(app_data_dir);
        }
        DesktopProcess::Shell => {
            command
                .args(["app", "--system-desktop"])
                .stdout(std::io::stderr().as_fd().try_clone_to_owned()?);
        }
        DesktopProcess::Native(_) if direct_helium => {
            command
                .env_remove("YUOS_APPS_DIR")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={runtime}/bus"),
                )
                .env(
                    "XDG_DATA_DIRS",
                    std::env::join_paths([
                        home.join(".local/share/flatpak/exports/share"),
                        "/usr/local/share".into(),
                        "/usr/share".into(),
                        "/var/lib/flatpak/exports/share".into(),
                    ])
                    .map_err(|_| Error::Protocol("invalid desktop data path"))?,
                );
            let ext_dir = Path::new("/usr/share/yuos/extensions/yuos-agent-browser");
            if ext_dir.join("manifest.json").is_file() {
                command.arg(format!("--load-extension={}", ext_dir.display()));
            }
            if let Some(url) = take_pending_browser_url(&home) {
                command.arg(url);
            }
        }
        DesktopProcess::Native(desktop_id) => {
            command
                .args(["--", &desktop_id])
                .env_remove("YUOS_APPS_DIR")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path={runtime}/bus"),
                )
                .env(
                    "XDG_DATA_DIRS",
                    std::env::join_paths([
                        home.join(".local/share/flatpak/exports/share"),
                        "/usr/local/share".into(),
                        "/usr/share".into(),
                        "/var/lib/flatpak/exports/share".into(),
                    ])
                    .map_err(|_| Error::Protocol("invalid desktop data path"))?,
                );
        }
        DesktopProcess::Agent => {
            command.env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={runtime}/bus"),
            );
        }
    }
    if let Some(uri) = launch_uri {
        command.arg(uri);
    }
    unsafe {
        command.pre_exec(move || {
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::EPERM));
            }
            containment::enter(membership)?;
            containment::set_oom_score_adj(oom_adj);
            if libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
                || libc::initgroups(name.as_ptr(), gid) != 0
                || libc::setresgid(gid, gid, gid) != 0
                || libc::setresuid(uid, uid, uid) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::EPERM));
            }
            libc::umask(0o077);
            if let Some(ref app_data_dir) = create_app_data_dir {
                let _ = std::fs::create_dir_all(app_data_dir);
                let owner_theme =
                    owner_home_for_pre_exec.join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
                if let Ok(is_dark) = std::fs::read_to_string(&owner_theme) {
                    let target_theme =
                        app_data_dir.join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
                    if let Some(parent_dir) = target_theme.parent() {
                        let _ = std::fs::create_dir_all(parent_dir);
                        let _ = std::fs::write(&target_theme, is_dark);
                    }
                }
            }
            Ok(())
        });
    }
    Ok(command.spawn()?)
}

fn spawn_compositor(
    controllers: &Controllers,
    containment: &Containment,
    descriptor: Connection,
) -> Result<Child, Error> {
    containment::protected_executable(COMPOSITOR)?;
    let uid = controllers.login.owner_uid;
    let (gid, name, home) = containment::account(uid)?;
    let runtime = format!("/run/user/{uid}");
    let metadata = std::fs::symlink_metadata(&runtime)?;
    if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(Error::Protocol(
            "login runtime directory is not owner-private",
        ));
    }
    let inherited =
        unsafe { libc::fcntl(descriptor.as_fd().as_raw_fd(), libc::F_DUPFD_CLOEXEC, 64) };
    if inherited < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let inherited = unsafe { OwnedFd::from_raw_fd(inherited) };
    let raw = inherited.as_raw_fd();
    let membership = containment.compositor_membership().as_raw_fd();
    let parent_pid = unsafe { libc::getpid() };
    let mut command = Command::new(COMPOSITOR);
    command
        .env_clear()
        .envs(controllers.locale.iter())
        .env("HOME", &home)
        .env(
            "USER",
            std::ffi::OsStr::new(name.to_str().map_err(|_| Error::Identity)?),
        )
        .env(
            "LOGNAME",
            std::ffi::OsStr::new(name.to_str().map_err(|_| Error::Identity)?),
        )
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", &runtime)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={runtime}/bus"),
        )
        .env("XDG_SESSION_TYPE", "wayland")
        .env("XDG_CURRENT_DESKTOP", "Hyprland")
        .env("XDG_SESSION_DESKTOP", "Hyprland")
        .env("DESKTOP_SESSION", DESKTOP_SESSION)
        .env("LIBINPUT_QUIRKS_DIR", "/usr/share/yuos-hyprland/libinput")
        .env("YUOS_DISPLAY_CONTROL_FD", "3")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    unsafe {
        command.pre_exec(move || {
            if libc::getppid() != parent_pid {
                return Err(std::io::Error::from_raw_os_error(libc::EPERM));
            }
            containment::enter(membership)?;
            containment::set_oom_score_adj(b"-900");
            if libc::dup2(raw, 3) < 0
                || libc::syscall(
                    libc::SYS_close_range,
                    4_u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) != 0
                || libc::initgroups(name.as_ptr(), gid) != 0
                || libc::setresgid(gid, gid, gid) != 0
                || libc::setresuid(uid, uid, uid) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                || libc::getppid() != parent_pid
            {
                return Err(std::io::Error::last_os_error());
            }
            libc::umask(0o077);
            Ok(())
        });
    }
    Ok(command.spawn()?)
}

fn ensure_session_directory() -> Result<(), Error> {
    match std::fs::create_dir(SESSION_DIRECTORY) {
        Ok(()) => {
            std::fs::set_permissions(SESSION_DIRECTORY, std::fs::Permissions::from_mode(0o755))?
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = std::fs::symlink_metadata(SESSION_DIRECTORY)?;
    if !metadata.is_dir() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
        return Err(Error::Protocol(
            "display session directory is not protected",
        ));
    }
    Ok(())
}
