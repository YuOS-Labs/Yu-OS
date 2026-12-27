//! "Hey <name>" voice wake: the owner's enrollment and the always-on listener
//! that opens Live Voice.
//!
//! Like "Hey Siri", the user says the wake phrase five times while enrolling,
//! most with a short request after it. Each utterance ends where the user
//! pauses; its "Hey <name>" part teaches how the name sounds and yields a
//! speaker embedding, computed on another thread while the next phrase is
//! recorded. The resident overlay instance then keeps the echo-cancelled
//! microphone open, spots the phrase on device and wakes only when the
//! speaker matches the enrolled profile. Audio stays in memory and is never
//! stored or uploaded.

mod engine;

use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdout};
use std::sync::Arc;
use std::time::Instant;

use cosmic::iced::Subscription;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

use crate::fl;

/// How many wake phrases the user says while enrolling.
pub(crate) const ENROLL_STEPS: usize = 5;

const CHUNK_SAMPLES: usize = engine::SAMPLE_RATE / 50;
/// Chunks per input-level update while enrolling (40 ms).
const LEVEL_CHUNKS: usize = 2;
/// Speech right after a captured phrase is the rest of its request, not a miss.
const AFTER_CAPTURE: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct WakeConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    name: String,
    /// How the owner said the name while enrolling, as model phone tokens.
    #[serde(default)]
    pronunciations: Vec<Vec<String>>,
    /// Normalized speaker embeddings of the enrolled wake phrases.
    #[serde(default)]
    profile: Vec<Vec<f32>>,
}

impl WakeConfig {
    fn path() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config/yuos/agent-wake.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Owner-only: the profile is a voice biometric.
    fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or_else(|| fl!("home-missing"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let partial = path.with_extension("json.partial");
        let json = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)
            .and_then(|mut file| file.write_all(&json))
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|error| format!("{}: {error}", path.display()))
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The enrollment microphone is open.
    Ready,
    /// Peak input level of the last 40 ms while enrolling.
    Level(f32),
    /// An enrollment utterance had "Hey <name>"; carries how the name sounded
    /// when it is close enough to the first recording to detect.
    Captured(Option<Vec<String>>),
    /// An enrollment utterance without the wake phrase.
    Missed,
    /// Speaker embedding of a captured phrase.
    Embedded(Vec<f32>),
    /// The owner said the wake phrase.
    Wake,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Enrollment {
    names: Vec<Vec<String>>,
    pub(crate) captured: usize,
    profile: Vec<Vec<f32>>,
    pub(crate) ready: bool,
    pub(crate) level: f32,
    pub(crate) captured_at: Option<Instant>,
    pub(crate) missed_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct WakeState {
    config: WakeConfig,
    profile: Arc<Vec<Vec<f32>>>,
    keywords: Option<String>,
    revision: u64,
    pub(crate) draft: String,
    enrollment: Option<Enrollment>,
    /// Enrollment just finished; Settings shows that the phrase is ready.
    pub(crate) finished: bool,
    pub(crate) error: Option<String>,
}

impl WakeState {
    pub(crate) fn load() -> Self {
        let mut state = Self::default();
        state.reload();
        state.draft = state.config.name.clone();
        state
    }

    /// Re-reads the configuration the Settings window saved.
    pub(crate) fn reload(&mut self) {
        self.config = WakeConfig::load();
        self.profile = Arc::new(self.config.profile.clone());
        self.keywords = engine::wake_keywords(&self.config.pronunciations);
        self.revision += 1;
    }

    pub(crate) fn is_on(&self) -> bool {
        self.config.enabled && self.is_enrolled()
    }

    pub(crate) fn is_enrolled(&self) -> bool {
        !self.config.profile.is_empty()
            && !self.config.pronunciations.is_empty()
            && self.config.name == self.draft.trim()
    }

    pub(crate) fn enrollment(&self) -> Option<&Enrollment> {
        self.enrollment.as_ref()
    }

    /// Wake phrase the user should say now, and the step number.
    pub(crate) fn prompt(&self) -> Option<(usize, String)> {
        let enrollment = self.enrollment.as_ref()?;
        let step = (enrollment.captured + 1).min(ENROLL_STEPS);
        let name = self.draft.trim();
        let phrase = match step {
            1 => fl!("wake-prompt-name", name = name),
            2 => fl!("wake-prompt-weather", name = name),
            3 => fl!("wake-prompt-timer", name = name),
            4 => fl!("wake-prompt-music", name = name),
            _ => fl!("wake-prompt-me", name = name),
        };
        Some((step, phrase))
    }

    /// Always-on listener, run by the resident overlay instance.
    pub(crate) fn listen(&self) -> Option<Subscription<Event>> {
        if !self.config.enabled || self.profile.is_empty() {
            return None;
        }
        Some(subscription(Key::Listen {
            revision: self.revision,
            keywords: self.keywords.clone()?,
            profile: Arc::clone(&self.profile),
        }))
    }

    /// One microphone session for the whole Settings enrollment.
    pub(crate) fn enroll(&self) -> Option<Subscription<Event>> {
        self.enrollment.as_ref()?;
        Some(subscription(Key::Enroll {
            revision: self.revision,
        }))
    }

    pub(crate) fn set_draft(&mut self, name: String) {
        self.draft = name;
        self.error = None;
        self.finished = false;
        if self.config.enabled && !self.is_enrolled() {
            self.config.enabled = false;
            self.persist();
        }
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.finished = false;
        if enabled && !self.is_enrolled() {
            self.start_enrollment();
            return;
        }
        self.config.enabled = enabled;
        self.persist();
    }

    pub(crate) fn start_enrollment(&mut self) {
        if self.draft.trim().is_empty() {
            self.error = Some(fl!("wake-name-required"));
            return;
        }
        self.error = None;
        self.finished = false;
        self.enrollment = Some(Enrollment::default());
        self.revision += 1;
        // The listener must not answer while the owner enrolls.
        let config = self.config.clone();
        self.config.enabled = false;
        self.persist();
        self.config = config;
    }

    pub(crate) fn cancel_enrollment(&mut self) {
        if self.enrollment.take().is_some() {
            self.persist();
        }
    }

    pub(crate) fn dismiss_finished(&mut self) {
        self.finished = false;
    }

    /// Microphone, phrase and embedding events of the enrollment.
    pub(crate) fn enrollment_event(&mut self, event: Event) {
        let Some(enrollment) = self.enrollment.as_mut() else {
            return;
        };
        match event {
            Event::Ready => enrollment.ready = true,
            Event::Level(level) => enrollment.level = level,
            Event::Captured(name) => {
                enrollment.captured += 1;
                enrollment.captured_at = Some(Instant::now());
                enrollment.missed_at = None;
                if let Some(name) = name
                    && !enrollment.names.contains(&name)
                {
                    enrollment.names.push(name);
                }
            }
            Event::Missed => enrollment.missed_at = Some(Instant::now()),
            Event::Embedded(embedding) => enrollment.profile.push(embedding),
            Event::Wake | Event::Failed(_) => return,
        }
        if enrollment.captured < ENROLL_STEPS || enrollment.profile.len() < ENROLL_STEPS {
            return;
        }
        let Some(enrollment) = self.enrollment.take() else {
            return;
        };
        self.config = WakeConfig {
            enabled: true,
            name: self.draft.trim().to_string(),
            pronunciations: enrollment.names,
            profile: enrollment.profile,
        };
        self.persist();
        self.profile = Arc::new(self.config.profile.clone());
        self.keywords = engine::wake_keywords(&self.config.pronunciations);
        self.finished = true;
    }

    pub(crate) fn failed(&mut self, error: String) {
        tracing::warn!("voice wake: {error}");
        if self.enrollment.is_some() {
            self.error = Some(error);
            self.cancel_enrollment();
        }
    }

    fn persist(&mut self) {
        if let Err(error) = self.config.save() {
            self.error = Some(error);
        }
        crate::overlay::send_wake_reload();
    }
}

#[derive(Clone)]
enum Key {
    Listen {
        revision: u64,
        keywords: String,
        profile: Arc<Vec<Vec<f32>>>,
    },
    Enroll {
        revision: u64,
    },
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Key::Listen {
                revision, keywords, ..
            } => {
                0u8.hash(state);
                revision.hash(state);
                keywords.hash(state);
            }
            Key::Enroll { revision } => {
                1u8.hash(state);
                revision.hash(state);
            }
        }
    }
}

/// Dropping the subscription closes the channel, which stops the capture.
fn subscription(key: Key) -> Subscription<Event> {
    Subscription::run_with(key, |key| {
        let key = key.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let spawned = std::thread::Builder::new()
            .name("yuos-agent-ui:wake".into())
            .spawn(move || {
                let result = match &key {
                    Key::Listen {
                        keywords, profile, ..
                    } => listen(keywords, profile, &tx),
                    Key::Enroll { .. } => enroll(&tx),
                };
                if let Err(error) = result {
                    let _ = tx.send(Event::Failed(error));
                }
            });
        async_stream::stream! {
            if let Err(error) = spawned {
                yield Event::Failed(error.to_string());
                return;
            }
            while let Some(event) = rx.recv().await {
                yield event;
            }
        }
    })
}

fn record() -> Result<(Child, ChildStdout), String> {
    let mut capture = std::process::Command::new("/usr/bin/pw-record")
        .args(["--target", crate::recorder::ECHO_CANCEL_SOURCE])
        .args(["--rate", "16000", "--channels", "1", "--format", "f32"])
        .args(["--latency", "20ms", "--raw", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("{}: {error}", fl!("mic-record-failed")))?;
    let audio = capture.stdout.take().ok_or("pw-record has no stdout")?;
    Ok((capture, audio))
}

fn read_chunk(audio: &mut ChildStdout, bytes: &mut [u8]) -> Result<Vec<f32>, String> {
    audio
        .read_exact(bytes)
        .map_err(|error| format!("{}: {error}", fl!("mic-ended")))?;
    Ok(bytes
        .chunks_exact(4)
        .map(|sample| f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]))
        .collect())
}

fn listen(keywords: &str, profile: &[Vec<f32>], tx: &UnboundedSender<Event>) -> Result<(), String> {
    let mut detector = engine::Detector::new(keywords)?;
    let encoder = engine::SpeakerEncoder::new()?;
    let (mut capture, mut audio) = record()?;
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 4];
    let result = loop {
        if tx.is_closed() {
            break Ok(());
        }
        let chunk = match read_chunk(&mut audio, &mut bytes) {
            Ok(chunk) => chunk,
            Err(error) => break Err(error),
        };
        let Some(phrase) = detector.push(&chunk) else {
            continue;
        };
        let Some(embedding) = encoder.embed(&phrase) else {
            continue;
        };
        let score = engine::speaker_score(profile, &embedding);
        let owner = score >= engine::SPEAKER_THRESHOLD;
        tracing::info!(score, owner, "voice wake phrase heard");
        if owner && tx.send(Event::Wake).is_err() {
            break Ok(());
        }
    };
    let _ = capture.kill();
    let _ = capture.wait();
    result
}

fn enroll(tx: &UnboundedSender<Event>) -> Result<(), String> {
    let mut utterances = engine::Utterances::new()?;
    // Embeddings are computed here while the next phrase is recorded.
    let (phrases, queue) = std::sync::mpsc::channel::<Vec<f32>>();
    let embedded = tx.clone();
    std::thread::Builder::new()
        .name("yuos-agent-ui:wake-embed".into())
        .spawn(move || {
            let encoder = match engine::SpeakerEncoder::new() {
                Ok(encoder) => encoder,
                Err(error) => {
                    let _ = embedded.send(Event::Failed(error));
                    return;
                }
            };
            for audio in queue {
                let event = match encoder.embed(&audio) {
                    Some(embedding) => Event::Embedded(embedding),
                    None => Event::Failed(fl!("wake-learn-failed")),
                };
                if embedded.send(event).is_err() {
                    return;
                }
            }
        })
        .map_err(|error| error.to_string())?;
    let (mut capture, mut audio) = record()?;
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 4];
    let mut first: Option<Vec<String>> = None;
    let mut captured = 0;
    let mut captured_at: Option<Instant> = None;
    let mut chunks = 0usize;
    let mut peak = 0.0f32;
    let result = loop {
        if tx.is_closed() {
            break Ok(());
        }
        let chunk = match read_chunk(&mut audio, &mut bytes) {
            Ok(chunk) => chunk,
            Err(error) => break Err(error),
        };
        if chunks == 0 {
            let _ = tx.send(Event::Ready);
        }
        chunks += 1;
        peak = chunk
            .iter()
            .fold(peak, |peak, sample| peak.max(sample.abs()));
        if chunks % LEVEL_CHUNKS == 0 {
            let _ = tx.send(Event::Level(peak));
            peak = 0.0;
        }
        if captured == ENROLL_STEPS {
            continue;
        }
        let Some(utterance) = utterances.push(&chunk) else {
            continue;
        };
        let event = match utterance.phrase(first.as_deref()) {
            Some(phrase) => {
                captured += 1;
                let name = phrase.matches.then(|| phrase.name.clone());
                first.get_or_insert(phrase.name);
                let _ = phrases.send(phrase.audio);
                captured_at = Some(Instant::now());
                Event::Captured(name)
            }
            None if !utterance.is_speech()
                || captured_at.is_some_and(|at| at.elapsed() < AFTER_CAPTURE) =>
            {
                continue;
            }
            None => Event::Missed,
        };
        if tx.send(event).is_err() {
            break Ok(());
        }
    };
    let _ = capture.kill();
    let _ = capture.wait();
    result
}
