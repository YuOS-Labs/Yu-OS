use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::thread;

use zbus::blocking::{proxy::SignalIterator, Connection, Proxy};

use yuos_display_control::Error;
use zbus::zvariant::OwnedFd;

const STARTUP: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) struct SleepWatcher {
    socket: UnixStream,
    lock_window: std::time::Duration,
}

impl SleepWatcher {
    pub fn start() -> Result<Self, Error> {
        let (mut host, worker) = UnixStream::pair()?;
        thread::Builder::new()
            .name("yuos-logind-sleep".into())
            .spawn(move || {
                let mut worker = worker;
                if let Err(error) = run(&mut worker) {
                    eprintln!("logind sleep preparation failed: {error}");
                    let _ = worker.write_all(b"E");
                }
            })?;
        let lock_window = wait_ready(&mut host)?;
        host.set_nonblocking(true)?;
        Ok(Self {
            socket: host,
            lock_window,
        })
    }

    pub fn lock_window(&self) -> std::time::Duration {
        self.lock_window
    }

    pub fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        use std::os::fd::AsFd;
        self.socket.as_fd()
    }

    pub fn take_prepare(&mut self) -> Result<bool, Error> {
        let mut event = [0];
        match self.socket.read(&mut event) {
            Ok(0) => Err(Error::Closed),
            Ok(_) if event[0] == b'S' => Ok(true),
            Ok(_) if event[0] == b'E' => {
                Err(Error::Protocol("logind sleep preparation worker failed"))
            }
            Ok(_) => Err(Error::Protocol("invalid logind sleep event")),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub fn acknowledge(&mut self) -> Result<(), Error> {
        self.socket.write_all(b"A")?;
        Ok(())
    }
}

fn wait_ready(socket: &mut UnixStream) -> Result<std::time::Duration, Error> {
    let mut descriptor = libc::pollfd {
        fd: std::os::fd::AsRawFd::as_raw_fd(socket),
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout = i32::try_from(STARTUP.as_millis()).unwrap_or(i32::MAX);
    let result = unsafe { libc::poll(&mut descriptor, 1, timeout) };
    if result < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if result == 0 {
        return Err(Error::Protocol("logind sleep inhibitor startup timed out"));
    }
    let mut ready = [0; 9];
    socket.read_exact(&mut ready)?;
    if ready[0] != b'R' {
        return Err(Error::Protocol(
            "could not initialize logind sleep inhibitor",
        ));
    }
    let max_usec = u64::from_le_bytes(ready[1..].try_into().expect("fixed inhibitor handshake"));
    let max_ms = max_usec / 1000;
    let lock_window_ms = max_ms.saturating_sub(250);
    if lock_window_ms == 0 {
        return Err(Error::Protocol(
            "logind delay window is too short to lock the display safely",
        ));
    }
    Ok(std::time::Duration::from_millis(lock_window_ms))
}

fn run(socket: &mut UnixStream) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let connection = Connection::system()?;
    let manager = Proxy::new(
        &connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let max_delay: u64 = manager.get_property("InhibitDelayMaxUSec")?;
    let mut signals = manager.receive_signal("PrepareForSleep")?;
    let mut inhibitor = Some(inhibit(&manager)?);
    let mut ready = false;

    loop {
        if !ready {
            socket.write_all(b"R")?;
            socket.write_all(&max_delay.to_le_bytes())?;
            ready = true;
        }

        let preparing: bool = manager.get_property("PreparingForSleep")?;
        if preparing || next_sleep_signal(&mut signals)? {
            socket.write_all(b"S")?;
            let mut response = [0];
            socket.read_exact(&mut response)?;
            if response[0] != b'A' {
                return Err("invalid sleep-preparation acknowledgement".into());
            }
            drop(inhibitor.take());
            while next_sleep_signal(&mut signals)? {}
            inhibitor = Some(inhibit(&manager)?);
        }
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
