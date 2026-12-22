use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::Duration;

use yuos_display_control::Error;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{message::Type, MatchRule};

const STARTUP: Duration = Duration::from_secs(5);
const LOGIND: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";

type Started = Option<(Proxy<'static>, bool)>;

/// This login's logind session: lock requests, whether it is on screen, and the
/// lock state that `yuos-switch-user` waits for before it leaves the desktop.
pub(super) struct SessionWatcher {
    socket: UnixStream,
    session: Proxy<'static>,
    on_screen: bool,
    locked: bool,
}

impl SessionWatcher {
    pub fn start(id: u32) -> Result<Option<Self>, Error> {
        let (socket, mut worker) = UnixStream::pair()?;
        socket.set_nonblocking(true)?;
        let (ready, started) = channel();
        thread::Builder::new()
            .name("yuos-logind-session".into())
            .spawn(move || {
                if let Err(error) = run(id, &mut worker, &ready) {
                    eprintln!("logind session watch failed: {error}");
                    let _ = worker.write_all(b"E");
                }
            })?;
        let started = started
            .recv_timeout(STARTUP)
            .map_err(|_| Error::Protocol("logind did not describe the login session"))?;
        Ok(started.map(|(session, on_screen)| Self {
            socket,
            session,
            on_screen,
            locked: false,
        }))
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    pub fn on_screen(&self) -> bool {
        self.on_screen
    }

    /// Applies pending logind events and returns whether one asked for a lock.
    pub fn take_lock_request(&mut self) -> Result<bool, Error> {
        let mut requested = false;
        let mut events = [0; 16];
        loop {
            match self.socket.read(&mut events) {
                Ok(0) => return Err(Error::Closed),
                Ok(count) => {
                    for event in &events[..count] {
                        match event {
                            b'L' => requested = true,
                            b'A' => self.on_screen = true,
                            b'I' => self.on_screen = false,
                            _ => return Err(Error::Protocol("logind session worker failed")),
                        }
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(requested),
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub fn report_locked(&mut self, locked: bool) {
        if self.locked == locked {
            return;
        }
        self.locked = locked;
        if let Err(error) = self.session.call_noreply("SetLockedHint", &locked) {
            eprintln!("logind lock state not updated: {error}");
        }
    }
}

fn run(
    id: u32,
    socket: &mut UnixStream,
    ready: &Sender<Started>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let connection = match Connection::system() {
        Ok(connection) => connection,
        Err(zbus::Error::InputOutput(error)) if error.kind() == ErrorKind::NotFound => {
            eprintln!("logind session integration unavailable: no system bus");
            ready.send(None)?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let manager = Proxy::new(
        &connection,
        LOGIND,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let path: OwnedObjectPath = manager.call("GetSession", &id.to_string())?;
    // Subscribe before reading the state, so no change in between is lost.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIND)?
        .path(path.clone())?
        .build();
    let signals = MessageIterator::for_match_rule(rule, &connection, None)?;
    let session = Proxy::new(&connection, LOGIND, path, SESSION)?;
    let on_screen = session.get_property("Active")?;
    ready.send(Some((session, on_screen)))?;

    for signal in signals {
        let signal = signal?;
        match signal.header().member().map(|member| member.as_str()) {
            Some("Lock") => socket.write_all(b"L")?,
            Some("PropertiesChanged") => {
                let (_, changed, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
                    signal.body().deserialize()?;
                if let Some(active) = changed.get("Active") {
                    socket.write_all(if bool::try_from(active)? { b"A" } else { b"I" })?;
                }
            }
            _ => {}
        }
    }
    Err("logind session signal stream ended".into())
}
