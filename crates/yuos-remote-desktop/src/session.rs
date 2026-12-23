//! Root per-session worker. Like greetd's session worker it owns one PAM
//! handle for authentication, the `yuos-desktop` login session (whose
//! `pam_yuos_display` hook starts the protected display host) and logout.
//!
//! stdin: `user\0password\0remote-host\0seat\0`; fd 3: control socket to the
//! daemon. Success sends `[1] uid` with the daemon's end of the bridge socket;
//! failure sends `[0] reason`. Closing the control socket logs the user out.

use std::ffi::{CStr, CString};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use anyhow::{anyhow, Context, Result};

use crate::pam::{Pam, PAM_DELETE_CRED, PAM_ESTABLISH_CRED, PAM_RHOST};
use crate::{camera, proto};

const DISPLAY_SESSION: &str = "/usr/local/bin/yuos-display-session";
const SELF: &str = "/usr/lib/yuos/bin/yuos-remote-desktop";

struct Account {
    name: CString,
    uid: u32,
    gid: u32,
    home: String,
    shell: String,
}

pub fn run() -> Result<()> {
    let control = unsafe { OwnedFd::from_raw_fd(3) };
    // Inherited without close-on-exec; user processes must not receive it.
    if unsafe { libc::fcntl(control.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut input = Vec::new();
    std::io::stdin().take(16 * 1024).read_to_end(&mut input)?;
    let result = {
        let fields: Vec<&str> = input
            .split(|byte| *byte == 0)
            .map(|field| std::str::from_utf8(field).unwrap_or(""))
            .collect();
        match fields.as_slice() {
            [user, password, rhost, seat, ..] => login(user, password, rhost, seat),
            _ => Err(anyhow!("malformed session request")),
        }
    };
    input.iter_mut().for_each(|byte| unsafe { std::ptr::write_volatile(byte, 0) });
    let (mut pam, account, seat) = match result {
        Ok(value) => value,
        Err(error) => {
            let mut message = vec![0u8];
            message.extend_from_slice(error.to_string().as_bytes());
            message.truncate(512);
            let _ = proto::send(control.as_raw_fd(), &message, None);
            return Err(error);
        }
    };
    let outcome = serve(&mut pam, &account, &seat, &control);
    if let Err(error) = pam.close_session() {
        tracing::warn!(%error, "closing the remote login session failed");
    }
    let _ = pam.setcred(PAM_DELETE_CRED);
    outcome
}

fn login(user: &str, password: &str, rhost: &str, seat: &str) -> Result<(Pam, Account, String)> {
    let mut pam = Pam::start("yuos-desktop", user, password)?;
    if !rhost.is_empty() {
        pam.set_item(PAM_RHOST, rhost)?;
    }
    pam.authenticate()?;
    pam.account()?;
    let account = account(&pam.user()?)?;
    pam.setcred(PAM_ESTABLISH_CRED)?;
    for variable in [
        "XDG_SESSION_TYPE=wayland".to_owned(),
        "XDG_SESSION_CLASS=user".to_owned(),
        "XDG_SESSION_DESKTOP=Hyprland".to_owned(),
        format!("XDG_SEAT={seat}"),
    ] {
        pam.putenv(&variable)?;
    }
    pam.open_session()?;
    Ok((pam, account, seat.to_owned()))
}

fn serve(pam: &mut Pam, account: &Account, seat: &str, control: &OwnedFd) -> Result<()> {
    let (daemon_end, bridge_end) = proto::seqpacket_pair()?;
    let mut ready = vec![1u8];
    ready.extend_from_slice(&account.uid.to_le_bytes());
    proto::send(control.as_raw_fd(), &ready, Some(daemon_end.as_raw_fd()))?;
    drop(daemon_end);

    let mut environment = pam.environment();
    environment.retain(|(name, _)| !matches!(name.as_str(), "HOME" | "USER" | "LOGNAME" | "SHELL" | "PATH"));
    environment.extend([
        ("HOME".to_owned(), account.home.clone()),
        ("USER".to_owned(), account.name.to_string_lossy().into_owned()),
        ("LOGNAME".to_owned(), account.name.to_string_lossy().into_owned()),
        ("SHELL".to_owned(), account.shell.clone()),
        ("PATH".to_owned(), "/usr/local/bin:/usr/bin:/bin".to_owned()),
        ("XDG_SEAT".to_owned(), seat.to_owned()),
        // The virtual display has no GPU render node; see yuos-display-host.
        ("LIBGL_ALWAYS_SOFTWARE".to_owned(), "1".to_owned()),
        ("NODEVICE_SELECT".to_owned(), "1".to_owned()),
    ]);
    let mut desktop = spawn(account, &environment, &[DISPLAY_SESSION, "--desktop"], None)?;
    // The bridge writes the session's camera device, for the client's camera.
    let chinese = crate::chinese(|name| environment.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()));
    let camera_name = if chinese { "远程摄像头" } else { "Remote Camera" };
    let camera = camera::Device::create(account.uid, account.gid, camera_name);
    let mut bridge_environment = environment.clone();
    bridge_environment.extend(camera.as_ref().map(|camera| ("YUOS_REMOTE_CAMERA".to_owned(), camera.path())));
    let mut bridge = spawn(
        account,
        &bridge_environment,
        &[DISPLAY_SESSION, "--exec", SELF, "bridge"],
        Some(bridge_end.as_raw_fd()),
    )?;
    drop(bridge_end);

    let ended = wait(&mut desktop, control);
    stop(&mut bridge);
    stop(&mut desktop);
    drop(camera);
    ended
}

fn account(name: &str) -> Result<Account> {
    let cname = CString::new(name)?;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut found = std::ptr::null_mut();
    let status = unsafe {
        libc::getpwnam_r(cname.as_ptr(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found)
    };
    if status != 0 || found.is_null() {
        return Err(anyhow!("unknown account {name}"));
    }
    let text = |pointer: *const libc::c_char| unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned();
    if entry.pw_uid == 0 {
        return Err(anyhow!("remote desktop sign-in is not available for root"));
    }
    Ok(Account {
        name: cname,
        uid: entry.pw_uid,
        gid: entry.pw_gid,
        home: text(entry.pw_dir),
        shell: text(entry.pw_shell),
    })
}

fn spawn(account: &Account, environment: &[(String, String)], argv: &[&str], fd3: Option<RawFd>) -> Result<Child> {
    let mut command = Command::new(argv[0]);
    command
        .args(&argv[1..])
        .env_clear()
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .current_dir(&account.home)
        .stdin(std::process::Stdio::null());
    let name = account.name.clone();
    let (uid, gid) = (account.uid, account.gid);
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0
                || libc::initgroups(name.as_ptr(), gid) != 0
                || libc::setresgid(gid, gid, gid) != 0
                || libc::setresuid(uid, uid, uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if let Some(fd) = fd3 {
                if libc::dup2(fd, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.spawn().with_context(|| format!("start {}", argv[0]))
}

/// Wait until the desktop logs out or the daemon closes the control socket.
fn wait(desktop: &mut Child, control: &OwnedFd) -> Result<()> {
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, desktop.id(), 0) } as RawFd;
    if pidfd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd) };
    loop {
        let mut fds = [
            libc::pollfd { fd: pidfd.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: control.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if fds[0].revents != 0 {
            tracing::info!("remote desktop session logged out");
            return Ok(());
        }
        if fds[1].revents != 0 {
            match proto::recv(control.as_raw_fd(), libc::MSG_DONTWAIT) {
                Ok(Some(_)) => continue,
                _ => {
                    tracing::info!("remote desktop daemon ended the session");
                    return Ok(());
                }
            }
        }
    }
}

fn stop(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
    for _ in 0..50 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.wait();
}
