//! Sound. While a client plays the session's audio, the bridge runs a
//! "Remote Audio" output in the session's PipeWire and passes on what apps
//! play into it; the daemon encodes it (Opus when the client has it, else PCM)
//! for the client's audio channel. Silence is not sent.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use ironrdp_rdpsnd::pdu::{AudioFormat, WaveFormat};
use ironrdp_rdpsnd::server::{NegotiatedFormat, RdpsndError};
use ironrdp_server::{RdpsndServerHandler, RdpsndServerMessage, ServerEvent, ServerEventSender, SoundServerFactory};
use opus2::{Application, Bitrate, Channels, Encoder};
use tokio::sync::mpsc::UnboundedSender;

use crate::server::Bound;

const FRAME_MS: u32 = 20;
const OPUS_BITRATE: i32 = 128_000;

/// The daemon's audio channel for one connection.
pub struct Factory(pub Arc<Bound>);

impl SoundServerFactory for Factory {
    fn build_backend(&self) -> Box<dyn RdpsndServerHandler> {
        let pcm = |rate: u32| AudioFormat {
            format: WaveFormat::PCM,
            n_channels: 2,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * 4,
            n_block_align: 4,
            bits_per_sample: 16,
            data: None,
        };
        let formats = vec![AudioFormat { format: WaveFormat::OPUS, ..pcm(48_000) }, pcm(48_000), pcm(44_100)];
        Box::new(Speaker { bound: self.0.clone(), formats })
    }
}

impl ServerEventSender for Factory {
    fn set_sender(&mut self, _sender: UnboundedSender<ServerEvent>) {}
}

struct Speaker {
    bound: Arc<Bound>,
    formats: Vec<AudioFormat>,
}

impl std::fmt::Debug for Speaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Speaker")
    }
}

impl RdpsndServerHandler for Speaker {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn choose_format<'a>(&mut self, common: &'a [NegotiatedFormat]) -> Option<&'a NegotiatedFormat> {
        common.first()
    }

    fn start(&mut self, format: &NegotiatedFormat) -> Result<(), Box<dyn RdpsndError>> {
        let output = Output::new(format.format()).map_err(|error| Box::new(error) as Box<dyn RdpsndError>)?;
        if let Some(link) = self.bound.link.get() {
            link.set_audio(&self.bound, Some(output));
        }
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(link) = self.bound.link.get() {
            link.set_audio(&self.bound, None);
        }
    }
}

/// Turns the session's PCM into waves for the client.
pub struct Output {
    pub rate: u32,
    pub channels: u32,
    encoder: Option<Encoder>,
    frame: usize,
    pending: Vec<u8>,
    started: Instant,
}

impl Output {
    fn new(format: &AudioFormat) -> opus2::Result<Self> {
        let encoder = match format.format {
            WaveFormat::OPUS => {
                let mut encoder = Encoder::new(format.n_samples_per_sec, Channels::Stereo, Application::LowDelay)?;
                encoder.set_bitrate(Bitrate::Bits(OPUS_BITRATE))?;
                Some(encoder)
            }
            _ => None,
        };
        let frame = (format.n_samples_per_sec * FRAME_MS / 1000) as usize * usize::from(format.n_channels) * 2;
        Ok(Self {
            rate: format.n_samples_per_sec,
            channels: u32::from(format.n_channels),
            encoder,
            frame,
            pending: Vec::new(),
            started: Instant::now(),
        })
    }

    /// Interleaved 16-bit samples in, whole frames out.
    pub fn push(&mut self, pcm: &[u8]) -> Vec<RdpsndServerMessage> {
        self.pending.extend_from_slice(pcm);
        let mut waves = Vec::new();
        while self.pending.len() >= self.frame {
            let frame: Vec<u8> = self.pending.drain(..self.frame).collect();
            if frame.iter().all(|&byte| byte == 0) {
                continue;
            }
            let data = match &mut self.encoder {
                Some(encoder) => {
                    let samples: Vec<i16> = frame.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect();
                    let mut packet = vec![0; 4000];
                    match encoder.encode(&samples, &mut packet) {
                        Ok(length) => {
                            packet.truncate(length);
                            packet
                        }
                        Err(error) => {
                            tracing::debug!(%error, "audio frame dropped");
                            continue;
                        }
                    }
                }
                None => frame,
            };
            waves.push(RdpsndServerMessage::Wave(data, self.started.elapsed().as_millis() as u32));
        }
        waves
    }
}

/// The bridge's side: the session's "Remote Audio" output, a PipeWire sink
/// that exists while the client plays. `pw-record` makes its capture stream
/// the sink and writes what reaches it to the pipe the bridge reads.
pub struct Sink {
    child: Child,
    stdout: ChildStdout,
}

impl Sink {
    pub fn open(rate: u32, channels: u32) -> Result<Self> {
        let name = if crate::chinese(|name| std::env::var(name).ok()) { "远程音频" } else { "Remote Audio" };
        let mut child = Command::new("pw-record")
            .args(["--raw", "--format", "s16", "--latency", "10ms"])
            .args(["--rate", &rate.to_string(), "--channels", &channels.to_string()])
            .args([
                "-P",
                &format!(
                    "{{ media.class = Audio/Sink node.name = yuos-remote-audio \
                     node.description = \"{name}\" priority.session = 2000 priority.driver = 2000 }}",
                ),
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().expect("piped");
        let fd = stdout.as_raw_fd();
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK) };
        Ok(Self { child, stdout })
    }

    pub fn fd(&self) -> i32 {
        self.stdout.as_raw_fd()
    }

    /// What arrived since the last read; `None` once the sink is gone.
    pub fn read(&mut self) -> Option<Vec<u8>> {
        let mut data = vec![0; 16 * 1024];
        match self.stdout.read(&mut data) {
            Ok(0) => None,
            Ok(length) => {
                data.truncate(length);
                Some(data)
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Some(Vec::new()),
            Err(_) => None,
        }
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
