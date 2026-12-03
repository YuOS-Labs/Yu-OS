use std::time::{Duration, Instant};

use cosmic::app::Task;
use futures::future::{AbortHandle, Abortable};

use crate::Message;
use crate::bridge::BridgeEndpoint;
use crate::fl;
use crate::recorder::{self, Recorder, RecordingMetrics};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VoiceMode {
    Draft,
    Agent,
    Dictation,
}

enum VoicePhase {
    Idle,
    Recording {
        recorder: Recorder,
        generation: u64,
        metrics: RecordingMetrics,
        mode: VoiceMode,
        partial_text: String,
        partial_in_flight: bool,
        partial_abort: Option<AbortHandle>,
        last_partial_samples: usize,
        started_at: Instant,
    },
    Processing {
        generation: u64,
        mode: VoiceMode,
        partial_text: String,
        held_ms: u64,
    },
}

pub(crate) enum VoiceTick {
    Continue,
    Stop,
    Failed(String),
}

pub(crate) struct VoiceState {
    generation: u64,
    phase: VoicePhase,
    abort: Option<AbortHandle>,
}

impl Default for VoiceState {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: VoicePhase::Idle,
            abort: None,
        }
    }
}

impl VoiceState {
    pub(crate) fn is_recording(&self) -> bool {
        matches!(self.phase, VoicePhase::Recording { .. })
    }

    pub(crate) fn is_processing(&self) -> bool {
        matches!(self.phase, VoicePhase::Processing { .. })
    }

    pub(crate) fn is_active(&self) -> bool {
        !matches!(self.phase, VoicePhase::Idle)
    }

    pub(crate) fn auto_send(&self) -> bool {
        self.mode() == VoiceMode::Agent
    }

    pub(crate) fn is_dictation(&self) -> bool {
        self.mode() == VoiceMode::Dictation
    }

    pub(crate) fn is_ptt(&self) -> bool {
        self.is_active() && self.mode() != VoiceMode::Draft
    }

    fn mode(&self) -> VoiceMode {
        match &self.phase {
            VoicePhase::Recording { mode, .. } | VoicePhase::Processing { mode, .. } => {
                *mode
            }
            VoicePhase::Idle => VoiceMode::Draft,
        }
    }

    pub(crate) fn partial_text(&self) -> &str {
        match &self.phase {
            VoicePhase::Recording { partial_text, .. }
            | VoicePhase::Processing { partial_text, .. } => partial_text.as_str(),
            VoicePhase::Idle => "",
        }
    }

    pub(crate) fn metrics(&self) -> Option<RecordingMetrics> {
        match &self.phase {
            VoicePhase::Recording { metrics, .. } => Some(*metrics),
            VoicePhase::Idle | VoicePhase::Processing { .. } => None,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn start(&mut self) -> Result<(), String> {
        self.start_with_mode(VoiceMode::Draft)
    }

    pub(crate) fn start_with_mode(&mut self, mode: VoiceMode) -> Result<(), String> {
        let recorder = Recorder::start().map_err(|error| error.to_string())?;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let metrics = recorder.metrics();
        self.phase = VoicePhase::Recording {
            recorder,
            generation,
            metrics,
            mode,
            partial_text: String::new(),
            partial_in_flight: false,
            partial_abort: None,
            last_partial_samples: 0,
            started_at: Instant::now(),
        };
        Ok(())
    }

    pub(crate) fn poll_partial(&mut self, endpoint: Option<BridgeEndpoint>) -> Task<Message> {
        let VoicePhase::Recording {
            recorder,
            generation,
            partial_in_flight,
            partial_abort,
            last_partial_samples,
            ..
        } = &mut self.phase
        else {
            return Task::none();
        };
        if *partial_in_flight {
            return Task::none();
        }
        let Ok(Some((sample_count, wav))) = recorder.snapshot_wav(*last_partial_samples, 600)
        else {
            return Task::none();
        };
        *partial_in_flight = true;
        *last_partial_samples = sample_count;
        let generation = *generation;
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        *partial_abort = Some(abort_handle);
        Task::perform(
            async move {
                let work = async move {
                    recorder::upload(endpoint, wav)
                        .await
                        .ok()
                        .filter(|(resp, _)| !resp.placeholder)
                        .map(|(resp, _)| resp.text)
                };
                match Abortable::new(work, abort_registration).await {
                    Ok(text) => text,
                    Err(_) => None,
                }
            },
            move |text| cosmic::Action::App(Message::VoicePartial { generation, text }),
        )
    }

    pub(crate) fn apply_partial(&mut self, generation: u64, text: Option<String>) {
        let VoicePhase::Recording {
            generation: active,
            partial_text,
            partial_in_flight,
            partial_abort,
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
        if let Some(text) = text
            && !text.trim().is_empty()
        {
            *partial_text = text.trim().to_string();
        }
    }

    pub(crate) fn stop(
        &mut self,
        endpoint: Option<BridgeEndpoint>,
    ) -> Result<Task<Message>, String> {
        let phase = std::mem::replace(&mut self.phase, VoicePhase::Idle);
        let VoicePhase::Recording {
            recorder,
            generation,
            mode,
            partial_text,
            mut partial_abort,
            started_at,
            ..
        } = phase
        else {
            self.phase = phase;
            return Ok(Task::none());
        };
        if let Some(abort) = partial_abort.take() {
            abort.abort();
        }
        let held_ms = started_at.elapsed().as_millis() as u64;
        self.phase = VoicePhase::Processing {
            generation,
            mode,
            partial_text,
            held_ms,
        };
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        self.abort = Some(abort_handle);
        Ok(Task::perform(
            async move {
                let work = async move {
                    let wav = tokio::task::spawn_blocking(move || recorder.stop())
                        .await
                        .map_err(|error| format!("{}: {error}", fl!("recorder-task-error")))?
                        .map_err(|error| format!("{}: {error}", fl!("recording-error")))?;
                    let (response, fresh_endpoint) = recorder::upload(endpoint, wav)
                        .await
                        .map_err(|error| format!("{}: {error}", fl!("upload-error")))?;
                    Ok((response.text, response.placeholder, fresh_endpoint))
                };
                match Abortable::new(work, abort_registration).await {
                    Ok(result) => result,
                    Err(_) => Err(fl!("cancel")),
                }
            },
            move |result| cosmic::Action::App(Message::VoiceFinished { generation, result }),
        ))
    }

    pub(crate) fn cancel(&mut self) -> Task<Message> {
        self.generation = self.generation.wrapping_add(1);
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        let phase = std::mem::replace(&mut self.phase, VoicePhase::Idle);
        match phase {
            VoicePhase::Recording {
                recorder,
                mut partial_abort,
                ..
            } => {
                if let Some(abort) = partial_abort.take() {
                    abort.abort();
                }
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || recorder.cancel())
                            .await
                            .map_err(|error| error.to_string())
                            .and_then(|result| result.map_err(|error| error.to_string()))
                    },
                    |_| cosmic::Action::None,
                )
            }
            VoicePhase::Idle | VoicePhase::Processing { .. } => Task::none(),
        }
    }

    pub(crate) fn tick(&mut self) -> VoiceTick {
        let VoicePhase::Recording {
            recorder,
            metrics,
            partial_abort,
            ..
        } = &mut self.phase
        else {
            return VoiceTick::Continue;
        };
        if let Some(error) = recorder.stream_error() {
            if let Some(abort) = partial_abort.take() {
                abort.abort();
            }
            self.generation = self.generation.wrapping_add(1);
            self.phase = VoicePhase::Idle;
            return VoiceTick::Failed(error);
        }
        *metrics = recorder.metrics();
        if metrics.elapsed >= Duration::from_secs(recorder::MAX_RECORDING_SECS) {
            VoiceTick::Stop
        } else {
            VoiceTick::Continue
        }
    }

    #[allow(dead_code)]
    pub(crate) fn finish(&mut self, generation: u64) -> bool {
        self.finish_meta(generation).is_some()
    }

    pub(crate) fn finish_meta(&mut self, generation: u64) -> Option<(VoiceMode, u64, String)> {
        let matches = generation == self.generation
            && matches!(
                self.phase,
                VoicePhase::Processing {
                    generation: active,
                    ..
                } if active == generation
            );
        if !matches {
            return None;
        }
        self.abort = None;
        match std::mem::replace(&mut self.phase, VoicePhase::Idle) {
            VoicePhase::Processing {
                mode,
                partial_text,
                held_ms,
                ..
            } => Some((mode, held_ms, partial_text)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/voice.rs"));
}
