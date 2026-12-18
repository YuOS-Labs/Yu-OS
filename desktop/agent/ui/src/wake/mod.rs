//! "Hey <name>" voice wake: the owner's enrollment and the always-on listener
//! that opens Live Voice.
//!
//! Like "Hey Siri", the user says the wake phrase five times while enrolling;
//! each phrase yields a speaker embedding. The resident overlay instance then
//! keeps the echo-cancelled microphone open, spots the phrase on device and
//! wakes only when the speaker matches the enrolled profile. Audio stays in a
//! few-second in-memory ring buffer and is never stored or uploaded.

mod engine;

use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use cosmic::iced::Subscription;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

/// What the user says after the wake phrase in each enrollment step.
pub(crate) const ENROLL_FOLLOW_UPS: [&str; 5] = [
    "",
    ", what's the weather today?",
    ", set a timer for three minutes",
    ", play some music",
    ", it's me",
];

const CHUNK_SAMPLES: usize = engine::SAMPLE_RATE / 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct WakeConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    name: String,
    /// Normalized speaker embeddings of the enrolled wake phrases.
    #[serde(default)]
    profile: Vec<Vec<f32>>,
}

impl WakeConfig {
    fn path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/yuos/agent-wake.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Owner-only: the profile is a voice biometric.
    fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("HOME is not set")?;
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
    /// Enrollment heard the wake phrase; carries its speaker embedding.
    Heard(Vec<f32>),
    /// The owner said the wake phrase.
    Wake,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct WakeState {
    config: WakeConfig,
    profile: Arc<Vec<Vec<f32>>>,
    keywords: Option<String>,
    revision: u64,
    pub(crate) draft: String,
    enrollment: Option<(String, Vec<Vec<f32>>)>,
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
        self.keywords = engine::wake_keywords(&self.config.name).ok();
        self.revision += 1;
    }

    pub(crate) fn is_on(&self) -> bool {
        self.config.enabled && self.is_enrolled()
    }

    pub(crate) fn is_enrolled(&self) -> bool {
        !self.config.profile.is_empty() && self.config.name == self.draft.trim()
    }

    pub(crate) fn is_enrolling(&self) -> bool {
        self.enrollment.is_some()
    }

    /// Wake phrase the user should say now, and the step number.
    pub(crate) fn prompt(&self) -> Option<(usize, String)> {
        let (_, heard) = self.enrollment.as_ref()?;
        let step = heard.len();
        Some((step + 1, format!("Hey {}{}", self.draft.trim(), ENROLL_FOLLOW_UPS[step])))
    }

    /// Always-on listener, run by the resident overlay instance.
    pub(crate) fn listen(&self) -> Option<Subscription<Event>> {
        if !self.config.enabled || self.profile.is_empty() {
            return None;
        }
        Some(subscription(Key {
            revision: self.revision,
            keywords: self.keywords.clone()?,
            profile: Some(Arc::clone(&self.profile)),
        }))
    }

    /// Microphone for the Settings enrollment.
    pub(crate) fn enroll(&self) -> Option<Subscription<Event>> {
        let (keywords, _) = self.enrollment.as_ref()?;
        Some(subscription(Key {
            revision: self.revision,
            keywords: keywords.clone(),
            profile: None,
        }))
    }

    pub(crate) fn set_draft(&mut self, name: String) {
        self.draft = name;
        self.error = None;
        if self.config.enabled && !self.is_enrolled() {
            self.config.enabled = false;
            self.persist();
        }
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled && !self.is_enrolled() {
            self.start_enrollment();
            return;
        }
        self.config.enabled = enabled;
        self.persist();
    }

    pub(crate) fn start_enrollment(&mut self) {
        match engine::wake_keywords(self.draft.trim()) {
            Ok(keywords) => {
                self.error = None;
                self.enrollment = Some((keywords, Vec::new()));
                self.revision += 1;
                // The listener must not answer while the owner enrolls.
                let config = self.config.clone();
                self.config.enabled = false;
                self.persist();
                self.config = config;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn cancel_enrollment(&mut self) {
        if self.enrollment.take().is_some() {
            self.persist();
        }
    }

    pub(crate) fn heard(&mut self, embedding: Vec<f32>) {
        let Some((_, heard)) = self.enrollment.as_mut() else {
            return;
        };
        heard.push(embedding);
        if heard.len() < ENROLL_FOLLOW_UPS.len() {
            return;
        }
        let profile = self.enrollment.take().map(|(_, heard)| heard).unwrap_or_default();
        self.config = WakeConfig {
            enabled: true,
            name: self.draft.trim().to_string(),
            profile,
        };
        self.persist();
        self.profile = Arc::new(self.config.profile.clone());
        self.keywords = engine::wake_keywords(&self.config.name).ok();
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
struct Key {
    revision: u64,
    keywords: String,
    /// `None` while enrolling.
    profile: Option<Arc<Vec<Vec<f32>>>>,
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.revision.hash(state);
        self.keywords.hash(state);
        self.profile.is_some().hash(state);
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
                if let Err(error) = listen(&key, &tx) {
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

fn listen(key: &Key, tx: &UnboundedSender<Event>) -> Result<(), String> {
    let mut detector = engine::Detector::new(&key.keywords)?;
    let encoder = engine::SpeakerEncoder::new()?;
    let mut capture = std::process::Command::new("/usr/bin/pw-record")
        .args(["--target", crate::recorder::ECHO_CANCEL_SOURCE, "--rate", "16000"])
        .args(["--channels", "1", "--format", "f32", "--latency", "20ms", "--raw", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("start pw-record: {error}"))?;
    let mut audio = capture.stdout.take().ok_or("pw-record has no stdout")?;
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 4];
    let result = loop {
        if tx.is_closed() {
            break Ok(());
        }
        if let Err(error) = audio.read_exact(&mut bytes) {
            break Err(format!("microphone capture ended: {error}"));
        }
        let chunk: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|sample| f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]))
            .collect();
        let Some(phrase) = detector.push(&chunk) else {
            continue;
        };
        let Some(embedding) = encoder.embed(&phrase) else {
            continue;
        };
        let event = match &key.profile {
            None => Event::Heard(embedding),
            Some(profile) => {
                let score = engine::speaker_score(profile, &embedding);
                let owner = score >= engine::SPEAKER_THRESHOLD;
                tracing::info!(score, owner, "voice wake phrase heard");
                if !owner {
                    continue;
                }
                Event::Wake
            }
        };
        if tx.send(event).is_err() {
            break Ok(());
        }
    };
    let _ = capture.kill();
    let _ = capture.wait();
    result
}
