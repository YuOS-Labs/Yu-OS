use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

use yuos_display_control::{wire::monotonic_ms, Error, InstanceId, ProcessIdentity};
use yuos_display_registry::containment;

const EXECUTABLE: &str = "/usr/libexec/yuos-hyprland/yuos-lockscreen";
pub(super) use yuos_display_registry::LOCK_START_MS;

pub(super) enum Status {
    Waiting,
    Locked,
    Unlocked,
}

pub(super) struct Locker {
    pub instance: InstanceId,
    child: Child,
    pidfd: OwnedFd,
    readiness: Option<UnixStream>,
    unlock_channel: Option<UnixStream>,
    pending_unlock: Option<InstanceId>,
    expires: u64,
    admitted: bool,
}

impl Locker {
    pub fn spawn(
        instance: InstanceId,
        expires: u64,
        uid: u32,
        membership: BorrowedFd<'_>,
    ) -> Result<(Self, UnixStream), Error> {
        containment::protected_executable(EXECUTABLE)?;
        let (gid, name, _) = containment::account(uid)?;
        let (server, client) = UnixStream::pair()?;
        let (readiness, signal) = UnixStream::pair()?;
        readiness.set_nonblocking(true)?;
        let client_fd = duplicate(&client)?;
        let signal_fd = duplicate(&signal)?;
        let group = membership.as_raw_fd();
        let (wayland, ready) = (client_fd.as_raw_fd(), signal_fd.as_raw_fd());
        let parent = unsafe { libc::getpid() };
        let mut command = Command::new(EXECUTABLE);
        command
            .args([
                "--config",
                "/dev/null",
                "--ready-fd",
                "4",
                "--color",
                "18151f",
                "--ring-color",
                "f7b7cb",
                "--indicator-idle-visible",
                "--ignore-empty-password",
            ])
            .env_clear()
            .env("WAYLAND_SOCKET", "3")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", "/")
            .env("LC_ALL", "C.UTF-8")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        unsafe {
            command.pre_exec(move || {
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::EPERM));
                }
                containment::enter(group)?;
                if libc::dup2(wayland, 3) < 0
                    || libc::dup2(ready, 4) < 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        5_u32,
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
                Ok(())
            });
        }
        let child = command.spawn()?;
        let pidfd = match ProcessIdentity::child(&child).and_then(|identity| identity.pidfd()) {
            Ok(pidfd) => pidfd,
            Err(error) => {
                let mut child = child;
                if let Err(kill_error) = child.kill() {
                    eprintln!("failed to stop untracked native locker: {kill_error}");
                }
                if let Err(wait_error) = child.wait() {
                    eprintln!("failed to reap untracked native locker: {wait_error}");
                }
                return Err(error);
            }
        };
        Ok((
            Self {
                instance,
                child,
                pidfd,
                readiness: Some(readiness),
                unlock_channel: None,
                pending_unlock: None,
                expires,
                admitted: false,
            },
            server,
        ))
    }

    pub fn is_locked(&self) -> bool {
        self.unlock_channel.is_some()
    }

    pub fn is_admitted(&self) -> bool {
        self.admitted
    }

    /// The compositor presents a lock only while it is on screen, so an
    /// admitted locker may wait for that without expiring.
    pub fn defer(&mut self) -> Result<(), Error> {
        self.expires = monotonic_ms()?.saturating_add(LOCK_START_MS);
        Ok(())
    }

    pub fn has_pending_unlock(&self) -> bool {
        self.pending_unlock.is_some()
    }

    pub fn pidfd(&self) -> BorrowedFd<'_> {
        self.pidfd.as_fd()
    }

    pub fn readiness_fd(&self) -> Option<BorrowedFd<'_>> {
        self.admitted
            .then(|| self.readiness.as_ref().map(AsFd::as_fd))
            .flatten()
    }

    pub fn remaining_ms(&self) -> Result<u64, Error> {
        Ok(self.expires.saturating_sub(monotonic_ms()?))
    }

    pub fn admit(&mut self) -> Result<(), Error> {
        if self.admitted || monotonic_ms()? >= self.expires {
            return Err(Error::Protocol("invalid native locker admission"));
        }
        self.admitted = true;
        Ok(())
    }

    /// Sends the authenticated root-only unlock byte on the private inherited
    /// socketpair (`fd 4`) to `yuos-lockscreen`.
    pub fn request_unlock(&mut self, unlock_instance: InstanceId) -> Result<bool, Error> {
        let Some(channel) = self.unlock_channel.as_mut() else {
            return Ok(false);
        };
        if self.pending_unlock.is_some() {
            return Ok(false);
        }
        channel.write_all(b"U")?;
        self.pending_unlock = Some(unlock_instance);
        Ok(true)
    }

    pub fn take_pending_unlock(&mut self) -> Option<InstanceId> {
        self.pending_unlock.take()
    }

    pub fn poll(&mut self) -> Result<Status, Error> {
        if let Some(status) = self.child.try_wait()? {
            return if self.readiness.is_none() && status.success() {
                Ok(Status::Unlocked)
            } else {
                Err(Error::Protocol(
                    "native locker exited without checked PAM unlock",
                ))
            };
        }
        if self.readiness.is_some() && monotonic_ms()? >= self.expires {
            return Err(Error::Timeout);
        }
        let Some(readiness) = self.readiness.as_mut() else {
            return Ok(Status::Waiting);
        };
        if self.admitted {
            let mut marker = [0];
            match readiness.read(&mut marker) {
                Ok(1) if marker == *b"\n" => {
                    self.unlock_channel = self.readiness.take();
                    return Ok(Status::Locked);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
                _ => return Err(Error::Protocol("invalid native locker readiness")),
            }
        }
        Ok(Status::Waiting)
    }

    pub fn reap(mut self) -> Result<(), Error> {
        self.child.wait()?;
        Ok(())
    }
}

fn duplicate(stream: &UnixStream) -> Result<std::os::fd::OwnedFd, Error> {
    use std::os::fd::FromRawFd;
    let fd = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 64) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}
