use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use zbus::blocking::{proxy::SignalIterator, Connection, Proxy};

use yuos_display_control::Error;
use zbus::zvariant::OwnedFd;

const STARTUP: Duration = Duration::from_secs(5);

pub(super) enum SleepEvent {
    Prepare,
    Resume,
}

pub(super) struct SleepWatcher {
    socket: UnixStream,
    lock_window: Duration,
}

impl SleepWatcher {
    pub fn start() -> Result<Option<Self>, Error> {
        let (mut host, worker) = UnixStream::pair()?;
        host.set_read_timeout(Some(STARTUP))?;
        thread::Builder::new()
            .name("yuos-logind-sleep".into())
            .spawn(move || {
                let mut worker = worker;
                if let Err(error) = run(&mut worker) {
                    eprintln!("logind sleep preparation failed: {error}");
                    let _ = worker.write_all(b"E");
                }
            })?;
        let mut marker = [0];
        host.read_exact(&mut marker)?;
        if marker == *b"N" {
            return Ok(None);
        }
        if marker != *b"R" {
            return Err(Error::Protocol("invalid logind sleep startup response"));
        }
        let mut max_usec = [0; 8];
        host.read_exact(&mut max_usec)?;
        let lock_window_ms = (u64::from_le_bytes(max_usec) / 1000).saturating_sub(250);
        if lock_window_ms == 0 {
            return Err(Error::Protocol("logind delay window is too short to lock"));
        }
        let lock_window = Duration::from_millis(lock_window_ms);
        host.set_read_timeout(None)?;
        host.set_nonblocking(true)?;
        Ok(Some(Self {
            socket: host,
            lock_window,
        }))
    }

    pub fn lock_window(&self) -> Duration {
        self.lock_window
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    pub fn take_event(&mut self) -> Result<Option<SleepEvent>, Error> {
        let mut event = [0];
        match self.socket.read(&mut event) {
            Ok(0) => Err(Error::Closed),
            Ok(_) if event[0] == b'S' => Ok(Some(SleepEvent::Prepare)),
            Ok(_) if event[0] == b'W' => Ok(Some(SleepEvent::Resume)),
            Ok(_) if event[0] == b'E' => {
                Err(Error::Protocol("logind sleep preparation worker failed"))
            }
            Ok(_) => Err(Error::Protocol("invalid logind sleep event")),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn acknowledge(&mut self) -> Result<(), Error> {
        self.socket.write_all(b"A")?;
        Ok(())
    }
}

fn run(socket: &mut UnixStream) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let connection = match Connection::system() {
        Ok(connection) => connection,
        Err(zbus::Error::InputOutput(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("logind sleep integration unavailable: no system bus");
            socket.write_all(b"N")?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let manager = Proxy::new(
        &connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let max_delay: u64 = manager.get_property("InhibitDelayMaxUSec")?;
    let mut signals = manager.receive_signal("PrepareForSleep")?;
    let mut inhibitor = inhibit(&manager)?;
    let mut ready = [b'R'; 9];
    ready[1..].copy_from_slice(&max_delay.to_le_bytes());
    socket.write_all(&ready)?;

    loop {
        while !next_sleep_signal(&mut signals)? {}
        socket.write_all(b"S")?;
        let mut response = [0];
        socket.read_exact(&mut response)?;
        if response[0] != b'A' {
            return Err("invalid sleep-preparation acknowledgement".into());
        }
        drop(inhibitor);
        while next_sleep_signal(&mut signals)? {}
        inhibitor = loop {
            match inhibit(&manager) {
                Ok(inhibitor) => break inhibitor,
                Err(zbus::Error::MethodError(name, _, _))
                    if name.as_str() == "org.freedesktop.login1.OperationInProgress" =>
                {
                    // An immediate resuspend raced us. Keep the display locked.
                    while next_sleep_signal(&mut signals)? {}
                }
                Err(error) => return Err(error.into()),
            }
        };
        socket.write_all(b"W")?;
    }
}

fn inhibit(manager: &Proxy<'_>) -> Result<OwnedFd, zbus::Error> {
    manager.call(
        "Inhibit",
        &(
            "sleep",
            "Yu OS",
            "Lock the display before suspending",
            "delay",
        ),
    )
}

fn next_sleep_signal(
    signals: &mut SignalIterator<'_>,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    let message = signals.next().ok_or("logind sleep signal stream ended")?;
    Ok(message.body().deserialize()?)
}
