//! Microphone, on demand as with Windows: the client records only while an
//! app in the session records. The connection's first `AUDIO_INPUT` channel
//! only learns whether the client can record; the bridge then adds a "Remote
//! Microphone" to the session's PipeWire. When an app starts recording from
//! it, a channel of its own asks the client to record, and closing that
//! channel when the app stops ends the recording on the client.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStderr, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use ironrdp_rdpeai::server::RdpeaiServer;
use ironrdp_rdpsnd::pdu::{AudioFormat, WaveFormat};
use ironrdp_server::{RdpeaiServerBackend, RdpeaiServerFactory, RdpeaiServerMessage, ServerEvent, ServerEventSender};
use tokio::sync::mpsc::UnboundedSender;

use crate::proto::ToBridge;
use crate::server::{Bound, Link};

/// The format the client records in: 48 kHz mono PCM.
fn format() -> AudioFormat {
    AudioFormat {
        format: WaveFormat::PCM,
        n_channels: 1,
        n_samples_per_sec: 48_000,
        n_avg_bytes_per_sec: 96_000,
        n_block_align: 2,
        bits_per_sample: 16,
        data: None,
    }
}

/// The connection's first channel, which only finds out whether the client
/// can record.
pub struct Factory(pub Arc<Bound>);

impl RdpeaiServerFactory for Factory {
    fn build_backend(&self) -> Box<dyn RdpeaiServerBackend> {
        Box::new(Probe { bound: self.0.clone(), formats: vec![format()] })
    }
}

impl ServerEventSender for Factory {
    fn set_sender(&mut self, _sender: UnboundedSender<ServerEvent>) {}
}

struct Probe {
    bound: Arc<Bound>,
    formats: Vec<AudioFormat>,
}

impl RdpeaiServerBackend for Probe {
    fn supported_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn on_formats_negotiated(&mut self, negotiated: &[AudioFormat]) {
        if let (Some(link), Some(format)) = (self.bound.link.get(), negotiated.first()) {
            link.microphone_available(&self.bound, format.clone());
        }
    }

    fn on_audio_data(&mut self, _format: &AudioFormat, _data: &[u8]) {}
}

/// One recording: its channel's ID once the server created it, and whether
/// the session still records.
#[derive(Default)]
pub struct Recording {
    channel: AtomicU32,
    wanted: AtomicBool,
}

impl Recording {
    /// Ask the client to record on a channel of its own.
    pub fn start(link: Arc<Link>, events: UnboundedSender<ServerEvent>, format: AudioFormat) -> Arc<Self> {
        let recording = Arc::new(Self { channel: AtomicU32::new(0), wanted: AtomicBool::new(true) });
        let shared = recording.clone();
        let _ = events.clone().send(ServerEvent::CreateDynamicChannel(Box::new(move |channel| {
            shared.channel.store(channel, Ordering::Release);
            Box::new(RdpeaiServer::new(Box::new(Capture { link, events, recording: shared, formats: vec![format] })))
        })));
        recording
    }

    /// End the recording; a channel still being created closes once it starts.
    pub fn stop(&self, events: &UnboundedSender<ServerEvent>) {
        self.wanted.store(false, Ordering::Release);
        close(events, self.channel.load(Ordering::Acquire));
    }
}

fn close(events: &UnboundedSender<ServerEvent>, channel: u32) {
    if channel != 0 {
        let _ = events.send(ServerEvent::CloseDynamicChannel { channel_id: channel, is_current: Box::new(|| true) });
    }
}

struct Capture {
    link: Arc<Link>,
    events: UnboundedSender<ServerEvent>,
    recording: Arc<Recording>,
    formats: Vec<AudioFormat>,
}

impl RdpeaiServerBackend for Capture {
    fn supported_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn on_formats_negotiated(&mut self, negotiated: &[AudioFormat]) {
        let channel = self.recording.channel.load(Ordering::Acquire);
        match negotiated.first() {
            Some(format) if self.recording.wanted.load(Ordering::Acquire) => {
                let _ = self.events.send(ServerEvent::Rdpeai(RdpeaiServerMessage::OpenOnChannel {
                    channel_id: channel,
                    // 20 ms packets.
                    frames_per_packet: format.n_samples_per_sec / 50,
                    initial_format: 0,
                    capture_format: format.clone(),
                }));
            }
            _ => close(&self.events, channel),
        }
    }

    fn on_audio_data(&mut self, _format: &AudioFormat, data: &[u8]) {
        if self.recording.wanted.load(Ordering::Acquire) {
            for chunk in data.chunks(32 * 1024) {
                self.link.send_with(ToBridge::MicrophoneData(chunk.to_vec()), None);
            }
        }
    }
}

/// The bridge's side: the session's "Remote Microphone", a PipeWire source
/// that `pw-play` makes of the PCM written to it. `pw-play` reports when an
/// app starts and stops recording from it, and blocks its own loop when it has
/// nothing to read, so while an app records it gets audio at the real-time
/// rate: the client's once enough has arrived to ride out network jitter,
/// silence otherwise. What it has not played when the app stops would start
/// the next recording, so the source then starts afresh.
pub struct Source {
    rate: u32,
    channels: u32,
    child: Child,
    stdin: ChildStdin,
    stderr: ChildStderr,
    lines: Vec<u8>,
    /// Bytes per 10 ms.
    tick: usize,
    pending: VecDeque<u8>,
    /// Client audio is playing; after running dry it waits for `PRIME` again.
    primed: bool,
    /// When the next 10 ms are due, while an app records.
    next: Option<Instant>,
}

const TICK: Duration = Duration::from_millis(10);
/// Audio buffered ahead of `pw-play`'s reads, in ticks.
const PREBUFFER: usize = 4;
/// Client audio gathered before it plays, in ticks.
const PRIME: usize = 3;
/// The most client audio kept waiting, in ticks; older audio is dropped.
const BACKLOG: usize = 10;

impl Source {
    pub fn open(rate: u32, channels: u32) -> Result<Self> {
        let name = if crate::chinese(|name| std::env::var(name).ok()) { "远程麦克风" } else { "Remote Microphone" };
        let mut child = Command::new("pw-play")
            .args(["-v", "--raw", "--format", "s16", "--latency", "10ms"])
            .args(["--rate", &rate.to_string(), "--channels", &channels.to_string()])
            .args([
                "-P",
                &format!(
                    "{{ media.class = Audio/Source node.name = yuos-remote-microphone \
                     node.description = \"{name}\" priority.session = 3000 priority.driver = 3000 }}",
                ),
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        for fd in [stdin.as_raw_fd(), stderr.as_raw_fd()] {
            unsafe { libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK) };
        }
        let tick = (rate / 100 * channels * 2) as usize;
        Ok(Self {
            rate,
            channels,
            child,
            stdin,
            stderr,
            lines: Vec::new(),
            tick,
            pending: VecDeque::new(),
            primed: false,
            next: None,
        })
    }

    /// The same source without what is left of the last recording.
    pub fn reopen(self) -> Result<Self> {
        let (rate, channels) = (self.rate, self.channels);
        drop(self);
        Self::open(rate, channels)
    }

    pub fn fd(&self) -> i32 {
        self.stderr.as_raw_fd()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.next
    }

    /// Whether an app started (`Some(true)`) or stopped (`Some(false)`)
    /// recording, from `pw-play`'s reports; `Err` once it exited.
    pub fn changed(&mut self) -> std::io::Result<Option<bool>> {
        let mut data = [0; 4096];
        match self.stderr.read(&mut data) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(length) => self.lines.extend_from_slice(&data[..length]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        let mut changed = None;
        while let Some(end) = self.lines.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.lines.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(state) = line.trim().strip_prefix("stream state changed ") {
                let streaming = state.ends_with("-> streaming");
                if streaming != self.next.is_some() {
                    self.pending.clear();
                    self.primed = false;
                    self.next = None;
                    if streaming {
                        self.write(&vec![0; self.tick * PREBUFFER]);
                        self.next = Some(Instant::now() + TICK);
                    }
                    changed = Some(streaming);
                }
            }
        }
        Ok(changed)
    }

    /// Client audio to play from the source.
    pub fn push(&mut self, pcm: &[u8]) {
        if self.next.is_some() {
            self.pending.extend(pcm);
            let excess = self.pending.len().saturating_sub(self.tick * BACKLOG);
            self.pending.drain(..excess);
        }
    }

    /// Write the ticks that are due.
    pub fn pace(&mut self) {
        let now = Instant::now();
        while let Some(next) = self.next.filter(|next| *next <= now) {
            self.primed = if self.primed { self.pending.len() >= self.tick } else { self.pending.len() >= self.tick * PRIME };
            let chunk: Vec<u8> = match self.primed {
                true => self.pending.drain(..self.tick).collect(),
                false => vec![0; self.tick],
            };
            self.write(&chunk);
            // After a stall, start again from now instead of catching up.
            self.next = Some(if now - next > TICK * PREBUFFER as u32 { now + TICK } else { next + TICK });
        }
    }

    /// Writes of up to `PIPE_BUF` bytes are whole or not at all, so a full
    /// pipe drops a tick without splitting a sample.
    fn write(&mut self, data: &[u8]) {
        for chunk in data.chunks((4096 / self.tick).max(1) * self.tick) {
            let _ = self.stdin.write(chunk);
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
