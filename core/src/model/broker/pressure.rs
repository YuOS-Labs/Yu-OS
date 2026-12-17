//! Event-driven Linux PSI (`/proc/pressure/memory`) pressure listener.
//!
//! Blocks in the kernel on `poll(POLLPRI)` with zero periodic wakeups and
//! notifies the broker immediately when memory stalls exceed the threshold.

use std::sync::Arc;

use tokio::sync::Notify;

#[cfg(target_os = "linux")]
pub struct PressureWatcher {
    stop_wr: i32,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(target_os = "linux"))]
pub struct PressureWatcher;

impl PressureWatcher {
    /// Register an unprivileged PSI memory trigger (`some 150000 2000000`, i.e.
    /// 150 ms stall inside a 2 s window — Linux requires a multiple of 2 s for
    /// unprivileged triggers). Returns `None` if PSI is unavailable.
    #[cfg(target_os = "linux")]
    pub fn start(notify: Arc<Notify>) -> Option<Self> {
        use std::ffi::CString;

        const TRIGGER: &[u8] = b"some 150000 2000000\0";
        let path = CString::new("/proc/pressure/memory").ok()?;
        let psi_fd = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
        if psi_fd < 0 {
            return None;
        }
        let written = unsafe {
            libc::write(
                psi_fd,
                TRIGGER.as_ptr().cast::<libc::c_void>(),
                TRIGGER.len(),
            )
        };
        if written < 0 {
            unsafe { libc::close(psi_fd) };
            return None;
        }

        let mut pipe_fds = [0i32; 2];
        if unsafe { libc::pipe(pipe_fds.as_mut_ptr()) } != 0 {
            unsafe { libc::close(psi_fd) };
            return None;
        }
        let (stop_rd, stop_wr) = (pipe_fds[0], pipe_fds[1]);

        let thread = std::thread::Builder::new()
            .name("yuos-psi-watch".into())
            .spawn(move || {
                let mut fds = [
                    libc::pollfd {
                        fd: psi_fd,
                        events: libc::POLLPRI,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: stop_rd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                loop {
                    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
                    if rc < 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        break;
                    }
                    if fds[1].revents != 0 {
                        break;
                    }
                    if (fds[0].revents & libc::POLLPRI) != 0 {
                        notify.notify_one();
                    }
                    if (fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        break;
                    }
                }
                unsafe {
                    libc::close(psi_fd);
                    libc::close(stop_rd);
                }
            })
            .ok()?;

        Some(Self {
            stop_wr,
            thread: Some(thread),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn start(_notify: Arc<Notify>) -> Option<Self> {
        None
    }
}

#[cfg(target_os = "linux")]
impl Drop for PressureWatcher {
    fn drop(&mut self) {
        let byte = [1u8];
        unsafe {
            let _ = libc::write(self.stop_wr, byte.as_ptr().cast::<libc::c_void>(), 1);
            libc::close(self.stop_wr);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
