//! Persistent hands-free voice conversation controller.
//!
//! Coordinates continuous VAD capture, live partial previews, half-duplex
//! echo avoidance during AI streaming/TTS playback, and idle auto-pause.

use std::time::{Duration, Instant};

use cosmic::app::Task;
use futures::future::{AbortHandle, Abortable};

use crate::Message;
use crate::bridge::BridgeEndpoint;
use crate::fl;
use crate::recorder::{self, ContinuousListener, RecordingMetrics};

const ECHO_COOLDOWN: Duration = Duration::from_millis(380);
const IDLE_AUTO_PAUSE: Duration = Duration::from_secs(600);

enum LivePhase {
    Off,
    Listening {
        listener: ContinuousListener,
        generation: u64,
        metrics: RecordingMetrics,
        partial_text: String,
        partial_in_flight: bool,
        partial_abort: Option<AbortHandle>,
        last_partial_samples: usize,
        last_activity: Instant,
    },
    Transcribing {
        listener: ContinuousListener,
        generation: u64,
        preview_text: String,
        abort: Option<AbortHandle>,
    },
    WaitingReply {
        listener: ContinuousListener,
        generation: u64,
        cooldown_until: Option<Instant>,
    },
    Paused,
}

pub(crate) enum LiveVoiceTick {
    Continue,
    Transcribe(Task<Message>),
    Partial(Task<Message>),
    AutoPaused,
    Failed(String),
}

pub(crate) struct LiveVoiceState {
    generation: u64,
    phase: LivePhase,
}

impl Default for LiveVoiceState {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: LivePhase::Off,
        }
    }
}

impl LiveVoiceState {
    pub(crate) fn is_active(&self) -> bool {
        !matches!(self.phase, LivePhase::Off)
    }

    pub(crate) fn is_listening(&self) -> bool {
        matches!(self.phase, LivePhase::Listening { .. })
    }

    pub(crate) fn is_transcribing(&self) -> bool {
        matches!(self.phase, LivePhase::Transcribing { .. })
    }

    pub(crate) fn is_waiting_reply(&self) -> bool {
        matches!(self.phase, LivePhase::WaitingReply { .. })
    }

    pub(crate) fn is_paused(&self) -> bool {
        matches!(self.phase, LivePhase::Paused)
    }

    pub(crate) fn needs_tick(&self) -> bool {
        matches!(
            self.phase,
            LivePhase::Listening { .. }
                | LivePhase::Transcribing { .. }
                | LivePhase::WaitingReply { .. }
        )
    }

    pub(crate) fn peak(&self) -> f32 {
        match &self.phase {
            LivePhase::Listening { metrics, .. } => metrics.peak,
            _ => 0.0,
        }
    }

    pub(crate) fn preview_text(&self) -> &str {
        match &self.phase {
            LivePhase::Listening { partial_text, .. } => partial_text.as_str(),
            LivePhase::Transcribing { preview_text, .. } => preview_text.as_str(),
            _ => "",
        }
    }

    pub(crate) fn start(&mut self) -> Result<(), String> {
        self.stop();
        let listener = ContinuousListener::start().map_err(|error| error.to_string())?;
        self.generation = self.generation.wrapping_add(1);
        let metrics = listener.metrics();
        self.phase = LivePhase::Listening {
            listener,
            generation: self.generation,
            metrics,
            partial_text: String::new(),
            partial_in_flight: false,
            partial_abort: None,
            last_partial_samples: 0,
            last_activity: Instant::now(),
        };
        Ok(())
    }

    /// Keep the dialog open in Live Voice mode, but release the microphone.
    pub(crate) fn pause(&mut self) {
        self.abort_inflight();
        self.generation = self.generation.wrapping_add(1);
        self.phase = LivePhase::Paused;
    }

    /// Exit Live Voice mode completely and release the microphone.
    pub(crate) fn stop(&mut self) {
        self.abort_inflight();
        self.generation = self.generation.wrapping_add(1);
        self.phase = LivePhase::Off;
    }

    /// Mute the continuous mic while an AI turn (or manual typed turn) runs.
    pub(crate) fn enter_waiting_reply(&mut self) {
        let phase = std::mem::replace(&mut self.phase, LivePhase::Off);
        match phase {
            LivePhase::Listening {
                listener,
                generation,
                mut partial_abort,
                ..
            } => {
                if let Some(abort) = partial_abort.take() {
                    abort.abort();
                }
                listener.set_muted(true);
                self.phase = LivePhase::WaitingReply {
                    listener,
                    generation,
                    cooldown_until: None,
                };
            }
            LivePhase::Transcribing {
                listener,
                generation,
                mut abort,
                ..
            } => {
                if let Some(abort) = abort.take() {
                    abort.abort();
                }
                listener.set_muted(true);
                self.phase = LivePhase::WaitingReply {
                    listener,
                    generation,
                    cooldown_until: None,
                };
            }
            other => {
                self.phase = other;
            }
        }
    }

    /// Immediately unmute and resume listening (used when user interrupts AI reply/TTS).
    pub(crate) fn interrupt_to_listen(&mut self) -> Result<(), String> {
        let phase = std::mem::replace(&mut self.phase, LivePhase::Off);
        match phase {
            LivePhase::WaitingReply {
                listener,
                generation,
                ..
            } => {
                listener.set_muted(false);
                let metrics = listener.metrics();
                self.phase = LivePhase::Listening {
                    listener,
                    generation,
                    metrics,
                    partial_text: String::new(),
                    partial_in_flight: false,
                    partial_abort: None,
                    last_partial_samples: 0,
                    last_activity: Instant::now(),
                };
                Ok(())
            }
            LivePhase::Transcribing {
                listener,
                generation,
                mut abort,
                ..
            } => {
                if let Some(abort) = abort.take() {
                    abort.abort();
                }
                listener.set_muted(false);
                let metrics = listener.metrics();
                self.phase = LivePhase::Listening {
                    listener,
                    generation,
                    metrics,
                    partial_text: String::new(),
                    partial_in_flight: false,
                    partial_abort: None,
                    last_partial_samples: 0,
                    last_activity: Instant::now(),
                };
                Ok(())
            }
            LivePhase::Paused | LivePhase::Off => self.start(),
            other => {
                self.phase = other;
                Ok(())
            }
        }
    }

    pub(crate) fn tick(
        &mut self,
        endpoint: Option<BridgeEndpoint>,
        ai_busy: bool,
    ) -> LiveVoiceTick {
        let phase = std::mem::replace(&mut self.phase, LivePhase::Off);
        match phase {
            LivePhase::Listening {
                listener,
                generation,
                mut partial_text,
                mut partial_in_flight,
                mut partial_abort,
                mut last_partial_samples,
                mut last_activity,
                ..
            } => {
                if let Some(err) = listener.stream_error() {
                    if let Some(abort) = partial_abort.take() {
                        abort.abort();
                    }
                    self.phase = LivePhase::Paused;
                    return LiveVoiceTick::Failed(err);
                }

                if ai_busy {
                    if let Some(abort) = partial_abort.take() {
                        abort.abort();
                    }
                    listener.set_muted(true);
                    self.phase = LivePhase::WaitingReply {
                        listener,
                        generation,
                        cooldown_until: None,
                    };
                    return LiveVoiceTick::Continue;
                }

                let metrics = listener.metrics();
                let speaking = listener.is_speaking();
                if speaking {
                    last_activity = Instant::now();
                }

                if let Some(wav) = listener.take_utterance() {
                    listener.set_muted(true);
                    if let Some(abort) = partial_abort.take() {
                        abort.abort();
                    }
                    let (abort_handle, abort_reg) = AbortHandle::new_pair();
                    self.phase = LivePhase::Transcribing {
                        listener,
                        generation,
                        preview_text: partial_text,
                        abort: Some(abort_handle),
                    };
                    let task = Task::perform(
                        async move {
                            let work = async move {
                                let (resp, fresh_ep) = recorder::upload(endpoint, wav)
                                    .await
                                    .map_err(|error| format!("{}: {error}", fl!("upload-error")))?;
                                Ok((resp.text, resp.placeholder, fresh_ep))
                            };
                            match Abortable::new(work, abort_reg).await {
                                Ok(result) => result,
                                Err(_) => Err(String::new()),
                            }
                        },
                        move |result| {
                            cosmic::Action::App(Message::LiveVoiceTranscribed {
                                generation,
                                result,
                            })
                        },
                    );
                    return LiveVoiceTick::Transcribe(task);
                }

                if !speaking {
                    partial_text.clear();
                    last_partial_samples = 0;
                    if let Some(abort) = partial_abort.take() {
                        abort.abort();
                        partial_in_flight = false;
                    }
                    if last_activity.elapsed() >= IDLE_AUTO_PAUSE {
                        self.phase = LivePhase::Paused;
                        return LiveVoiceTick::AutoPaused;
                    }
                } else if !partial_in_flight
                    && let Ok(Some((sample_count, wav))) =
                        listener.snapshot_speaking_wav(last_partial_samples)
                {
                    partial_in_flight = true;
                    let (abort_handle, abort_reg) = AbortHandle::new_pair();
                    partial_abort = Some(abort_handle);
                    self.phase = LivePhase::Listening {
                        listener,
                        generation,
                        metrics,
                        partial_text,
                        partial_in_flight,
                        partial_abort,
                        last_partial_samples,
                        last_activity,
                    };
                    let task = Task::perform(
                        async move {
                            let work = async move {
                                let (resp, _) = recorder::upload(endpoint, wav)
                                    .await
                                    .ok()
                                    .filter(|(resp, _)| !resp.placeholder)?;
                                Some((resp.text, sample_count))
                            };
                            match Abortable::new(work, abort_reg).await {
                                Ok(result) => result,
                                Err(_) => None,
                            }
                        },
                        move |result| {
                            let (text, sample_count) = result
                                .map(|(text, count)| (Some(text), Some(count)))
                                .unwrap_or((None, None));
                            cosmic::Action::App(Message::LiveVoicePartial {
                                generation,
                                text,
                                sample_count,
                            })
                        },
                    );
                    return LiveVoiceTick::Partial(task);
                }

                self.phase = LivePhase::Listening {
                    listener,
                    generation,
                    metrics,
                    partial_text,
                    partial_in_flight,
                    partial_abort,
                    last_partial_samples,
                    last_activity,
                };
                LiveVoiceTick::Continue
            }
            LivePhase::WaitingReply {
                listener,
                generation,
                mut cooldown_until,
            } => {
                if let Some(err) = listener.stream_error() {
                    self.phase = LivePhase::Paused;
                    return LiveVoiceTick::Failed(err);
                }
                if ai_busy {
                    cooldown_until = None;
                    self.phase = LivePhase::WaitingReply {
                        listener,
                        generation,
                        cooldown_until,
                    };
                    return LiveVoiceTick::Continue;
                }
                let target = *cooldown_until.get_or_insert_with(|| Instant::now() + ECHO_COOLDOWN);
                if Instant::now() >= target {
                    listener.set_muted(false);
                    let metrics = listener.metrics();
                    self.phase = LivePhase::Listening {
                        listener,
                        generation,
                        metrics,
                        partial_text: String::new(),
                        partial_in_flight: false,
                        partial_abort: None,
                        last_partial_samples: 0,
                        last_activity: Instant::now(),
                    };
                } else {
                    self.phase = LivePhase::WaitingReply {
                        listener,
                        generation,
                        cooldown_until: Some(target),
                    };
                }
                LiveVoiceTick::Continue
            }
            other => {
                self.phase = other;
                LiveVoiceTick::Continue
            }
        }
    }

    pub(crate) fn apply_partial(
        &mut self,
        generation: u64,
        text: Option<String>,
        sample_count: Option<usize>,
    ) {
        let LivePhase::Listening {
            generation: active,
            partial_text,
            partial_in_flight,
            partial_abort,
            last_partial_samples,
            ..
        } = &mut self.phase
        else {
            return;
        };
        if *active != generation {
            return;
        }
        *partial_in_flight = false;
        *partial_abort = None;
        if let Some(text) = text {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                *partial_text = trimmed.to_string();
            }
        }
        if let Some(count) = sample_count {
            *last_partial_samples = count;
        }
    }

    /// Consume the transcription result. Returns `Some(prompt)` when a
    /// meaningful utterance should be sent to the Agent (leaving the listener
    /// muted in `WaitingReply`); otherwise resumes `Listening` directly.
    pub(crate) fn finish_transcription(
        &mut self,
        generation: u64,
        transcript: Option<String>,
    ) -> Option<String> {
        let phase = std::mem::replace(&mut self.phase, LivePhase::Off);
        let LivePhase::Transcribing {
            listener,
            generation: active,
            ..
        } = phase
        else {
            self.phase = phase;
            return None;
        };
        if active != generation {
            self.phase = LivePhase::Transcribing {
                listener,
                generation: active,
                preview_text: String::new(),
                abort: None,
            };
            return None;
        }
        if let Some(prompt) = transcript
            .map(|s| s.trim().to_string())
            .filter(|s| is_meaningful_transcript(s))
        {
            listener.set_muted(true);
            self.phase = LivePhase::WaitingReply {
                listener,
                generation,
                cooldown_until: None,
            };
            Some(prompt)
        } else {
            listener.set_muted(false);
            let metrics = listener.metrics();
            self.phase = LivePhase::Listening {
                listener,
                generation,
                metrics,
                partial_text: String::new(),
                partial_in_flight: false,
                partial_abort: None,
                last_partial_samples: 0,
                last_activity: Instant::now(),
            };
            None
        }
    }

    fn abort_inflight(&mut self) {
        match &mut self.phase {
            LivePhase::Listening { partial_abort, .. } => {
                if let Some(abort) = partial_abort.take() {
                    abort.abort();
                }
            }
            LivePhase::Transcribing { abort, .. } => {
                if let Some(abort) = abort.take() {
                    abort.abort();
                }
            }
            _ => {}
        }
    }
}

fn is_meaningful_transcript(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}
