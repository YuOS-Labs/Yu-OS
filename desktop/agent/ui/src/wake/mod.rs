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

use crate::fl;

/// How many wake phrases the user says while enrolling.
pub(crate) const ENROLL_STEPS: usize = 5;

const CHUNK_SAMPLES: usize = engine::SAMPLE_RATE / 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct WakeConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    name: String,
    /// Model phone tokens learned from the first enrollment recording.
    #[serde(default)]
    pronunciation: Vec<String>,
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
    /// Enrollment heard a wake phrase and, on the first step, learned its sounds.
    Heard {
        embedding: Vec<f32>,
        pronunciation: Option<Vec<String>>,
    },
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
    enrollment: Option<Enrollment>,
    pub(crate) error: Option<String>,
}

struct Enrollment {
    keywords: Option<String>,
    pronunciation: Option<Vec<String>>,
    profile: Vec<Vec<f32>>,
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
        self.keywords = engine::wake_keywords(&self.config.pronunciation).ok();
        self.revision += 1;
    }

    pub(crate) fn is_on(&self) -> bool {
        self.config.enabled && self.is_enrolled()
    }

    pub(crate) fn is_enrolled(&self) -> bool {
        !self.config.profile.is_empty()
            && !self.config.pronunciation.is_empty()
            && self.config.name == self.draft.trim()
    }

    pub(crate) fn is_enrolling(&self) -> bool {
        self.enrollment.is_some()
    }

    /// Wake phrase the user should say now, and the step number.
    pub(crate) fn prompt(&self) -> Option<(usize, String)> {
        let enrollment = self.enrollment.as_ref()?;
        let step = enrollment.profile.len() + 1;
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
        if !self.config.enabled || self.profile.is_empty() || self.config.pronunciation.is_empty() {
            return None;
        }
        Some(subscription(Key {
            revision: self.revision,
            keywords: Some(self.keywords.clone()?),
            profile: Some(Arc::clone(&self.profile)),
            learn_pronunciation: false,
        }))
    }

    /// Microphone for the Settings enrollment.
    pub(crate) fn enroll(&self) -> Option<Subscription<Event>> {
        let enrollment = self.enrollment.as_ref()?;
        Some(subscription(Key {
            revision: self.revision,
            keywords: enrollment.keywords.clone(),
            profile: None,
            learn_pronunciation: enrollment.pronunciation.is_none(),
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
        if self.draft.trim().is_empty() {
            self.error = Some(fl!("wake-name-required"));
            return;
        }
        self.error = None;
        self.enrollment = Some(Enrollment {
            keywords: None,
            pronunciation: None,
            profile: Vec::new(),
        });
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

    pub(crate) fn heard(&mut self, embedding: Vec<f32>, pronunciation: Option<Vec<String>>) {
        let needs_pronunciation = self
            .enrollment
            .as_ref()
            .is_some_and(|enrollment| enrollment.pronunciation.is_none());
        if needs_pronunciation {
            let Some(pronunciation) = pronunciation else {
                self.cancel_enrollment();
                self.error = Some(fl!("wake-learn-failed"));
                return;
            };
            match engine::wake_keywords(&pronunciation) {
                Ok(keywords) => {
                    let Some(enrollment) = self.enrollment.as_mut() else {
                        return;
                    };
                    enrollment.pronunciation = Some(pronunciation);
                    enrollment.keywords = Some(keywords);
                    self.revision += 1;
                }
                Err(error) => {
                    self.cancel_enrollment();
                    self.error = Some(error);
                    return;
                }
            }
        }
        let Some(enrollment) = self.enrollment.as_mut() else {
            return;
        };
        enrollment.profile.push(embedding);
        if enrollment.profile.len() < ENROLL_STEPS {
            return;
        }
        let Some(enrollment) = self.enrollment.take() else {
            return;
        };
        let Some(pronunciation) = enrollment.pronunciation else {
            self.error = Some(fl!("wake-learn-failed"));
            return;
        };
        self.config = WakeConfig {
            enabled: true,
            name: self.draft.trim().to_string(),
            pronunciation,
            profile: enrollment.profile,
        };
        self.persist();
        self.profile = Arc::new(self.config.profile.clone());
        self.keywords = engine::wake_keywords(&self.config.pronunciation).ok();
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
    keywords: Option<String>,
    /// `None` while enrolling.
    profile: Option<Arc<Vec<Vec<f32>>>>,
    learn_pronunciation: bool,
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.revision.hash(state);
        self.keywords.hash(state);
        self.profile.is_some().hash(state);
        self.learn_pronunciation.hash(state);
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
    let mut detector = key
        .keywords
        .as_deref()
        .map(engine::Detector::new)
        .transpose()?;
    let encoder = engine::SpeakerEncoder::new()?;
    let mut pronunciation_decoder = key
        .learn_pronunciation
        .then(engine::PronunciationDecoder::new)
        .transpose()?;
    let mut capture = std::process::Command::new("/usr/bin/pw-record")
        .args([
            "--target",
            crate::recorder::ECHO_CANCEL_SOURCE,
            "--rate",
            "16000",
        ])
        .args([
            "--channels",
            "1",
            "--format",
            "f32",
            "--latency",
            "20ms",
            "--raw",
            "-",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("{}: {error}", fl!("mic-record-failed")))?;
    let mut audio = capture.stdout.take().ok_or("pw-record has no stdout")?;
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 4];
    let result = 'capture: loop {
        if tx.is_closed() {
            break 'capture Ok(());
        }
        if let Err(error) = audio.read_exact(&mut bytes) {
            break 'capture Err(format!("{}: {error}", fl!("mic-ended")));
        }
        let chunk: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|sample| f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]))
            .collect();
        if let Some(decoder) = pronunciation_decoder.as_mut() {
            let Some((tokens, phrase)) = decoder.push(&chunk) else {
                continue;
            };
            let pronunciation = match engine::pronunciation_from_utterance(&tokens) {
                Ok(pronunciation) => pronunciation,
                Err(error) => break 'capture Err(error),
            };
            let Some(embedding) = encoder.embed(&phrase) else {
                continue;
            };
            if tx
                .send(Event::Heard {
                    embedding,
                    pronunciation: Some(pronunciation),
                })
                .is_err()
            {
                break 'capture Ok(());
            }
            continue;
        }
        let Some(phrase) = detector.as_mut().and_then(|detector| detector.push(&chunk)) else {
            continue;
        };
        let Some(embedding) = encoder.embed(&phrase) else {
            continue;
        };
        let event = match &key.profile {
            None => Event::Heard {
                embedding,
                pronunciation: None,
            },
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
            break 'capture Ok(());
        }
    };
    let _ = capture.kill();
    let _ = capture.wait();
    result
}
