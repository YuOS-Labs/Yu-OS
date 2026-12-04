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
        stop_requested: bool,
        chunk_failed: bool,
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
            stop_requested: false,
            chunk_failed: false,
            started_at: Instant::now(),
        };
        Ok(())
    }

    pub(crate) fn poll_partial(&mut self, endpoint: Option<BridgeEndpoint>) -> Task<Message> {
        let VoicePhase::Recording {
            recorder,
            generation,
            mode,
            partial_text,
            partial_in_flight,
            partial_abort,
            last_partial_samples,
            stop_requested,
            chunk_failed,
            ..
        } = &mut self.phase
        else {
            return Task::none();
        };
        if *partial_in_flight || *chunk_failed || *stop_requested {
            return Task::none();
        }
        let Ok(Some((sample_count, wav))) = recorder.snapshot_chunk_wav(*last_partial_samples)
        else {
            return Task::none();
        };
        *partial_in_flight = true;
        let generation = *generation;
        let mode = *mode;
        let previous_text = partial_text.clone();
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        *partial_abort = Some(abort_handle);
        Task::perform(
            async move {
                let work = async move {
                    let (resp, _) = recorder::upload(endpoint, wav)
                        .await
                        .ok()
                        .filter(|(resp, _)| !resp.placeholder)?;
                    let mut merged_text = previous_text;
                    let delta = append_transcript_delta(&mut merged_text, &resp.text);
                    let insertion_error = if mode == VoiceMode::Dictation && !delta.is_empty() {
                        crate::dictation::insert(delta)
                            .await
                            .err()
                            .map(|error| error.to_string())
                    } else {
                        None
                    };
                    Some((resp.text, sample_count, insertion_error))
                };
                match Abortable::new(work, abort_registration).await {
                    Ok(result) => result,
                    Err(_) => None,
                }
            },
            move |result| {
                let (text, sample_count, insertion_error) = result
                    .map(|(text, sample_count, insertion_error)| {
                        (Some(text), Some(sample_count), insertion_error)
                    })
                    .unwrap_or((None, None, None));
                cosmic::Action::App(Message::VoicePartial {
                    generation,
                    text,
                    sample_count,
                    insertion_error,
                })
            },
        )
    }

    pub(crate) fn apply_partial(
        &mut self,
        generation: u64,
        text: Option<String>,
        sample_count: Option<usize>,
        insertion_error: Option<&str>,
    ) -> Option<bool> {
        let VoicePhase::Recording {
            generation: active,
            partial_text,
            partial_in_flight,
            partial_abort,
            last_partial_samples,
            stop_requested,
            chunk_failed,
            ..
        } = &mut self.phase
        else {
            return None;
        };
        if *active != generation {
            return None;
        }
        *partial_in_flight = false;
        *partial_abort = None;
        let should_stop = std::mem::take(stop_requested);
        if insertion_error.is_some() {
            *chunk_failed = true;
            return Some(should_stop);
        }
        if let Some(text) = text
            && !text.trim().is_empty()
        {
            append_transcript(partial_text, &text);
            if let Some(sample_count) = sample_count {
                *last_partial_samples = sample_count;
            }
        } else {
            *chunk_failed = true;
        }
        Some(should_stop)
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
            last_partial_samples,
            partial_in_flight,
            chunk_failed,
            started_at,
            ..
        } = phase
        else {
            self.phase = phase;
            return Ok(Task::none());
        };
        if partial_in_flight {
            self.phase = VoicePhase::Recording {
                metrics: recorder.metrics(),
                recorder,
                generation,
                mode,
                partial_text,
                partial_in_flight,
                partial_abort,
                last_partial_samples,
                stop_requested: true,
                chunk_failed,
                started_at,
            };
            return Ok(Task::none());
        }
        if let Some(abort) = partial_abort.take() {
            abort.abort();
        }
        let held_ms = started_at.elapsed().as_millis() as u64;
        self.phase = VoicePhase::Processing {
            generation,
            mode,
            partial_text: partial_text.clone(),
            held_ms,
        };
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        self.abort = Some(abort_handle);
        Ok(Task::perform(
            async move {
                let work = async move {
                    let fallback_to_full = chunk_failed
                        || (mode != VoiceMode::Dictation && partial_text.trim().is_empty());
                    let stopped = tokio::task::spawn_blocking(move || {
                        recorder.stop_after_sample(last_partial_samples, fallback_to_full)
                    })
                        .await
                        .map_err(|error| format!("{}: {error}", fl!("recorder-task-error")))?
                        .map_err(|error| format!("{}: {error}", fl!("recording-error")))?;
                    let (chunks, is_full_recording) = stopped;
                    if chunks.is_empty() {
                        let fresh_endpoint = match endpoint {
                            Some(endpoint) => endpoint,
                            None => crate::bridge::ensure_bridge_endpoint()
                                .await
                                .map_err(|error| {
                                    format!("{}: {error}", fl!("upload-error"))
                                })?,
                        };
                        return Ok((partial_text, false, fresh_endpoint));
                    }
                    let mut text = if is_full_recording {
                        String::new()
                    } else {
                        partial_text
                    };
                    let mut active_endpoint = endpoint;
                    let mut placeholder = false;
                    for wav in chunks {
                        let (response, fresh_endpoint) =
                            recorder::upload(active_endpoint, wav)
                                .await
                                .map_err(|error| {
                                    format!("{}: {error}", fl!("upload-error"))
                                })?;
                        active_endpoint = Some(fresh_endpoint);
                        placeholder |= response.placeholder;
                        append_transcript(&mut text, &response.text);
                    }
                    let fresh_endpoint = match active_endpoint {
                        Some(endpoint) => endpoint,
                        None => crate::bridge::ensure_bridge_endpoint()
                            .await
                            .map_err(|error| format!("{}: {error}", fl!("upload-error")))?,
                    };
                    Ok((text, placeholder, fresh_endpoint))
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

fn append_transcript(existing: &mut String, next: &str) {
    let next = next.trim();
    if next.is_empty() {
        return;
    }
    if existing.trim().is_empty() {
        existing.push_str(next);
        return;
    }

    let previous_chars: Vec<char> = existing
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let next_chars: Vec<char> = next
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let max_overlap = previous_chars.len().min(next_chars.len()).min(48);
    let min_overlap = if next_chars.first().is_some_and(|ch| is_cjk(*ch)) {
        2
    } else {
        3
    };
    let overlap = (min_overlap..=max_overlap)
        .rev()
        .find(|length| previous_chars[previous_chars.len() - length..] == next_chars[..*length])
        .unwrap_or(0);
    let mut remaining = next;
    if overlap > 0 {
        let mut matched = 0;
        for (index, ch) in next.char_indices() {
            if ch.is_alphanumeric() {
                matched += 1;
                if matched == overlap {
                    remaining = next[index + ch.len_utf8()..].trim_start();
                    break;
                }
            }
        }
    }
    if remaining.is_empty() {
        return;
    }

    let last = existing.chars().last().unwrap_or_default();
    let first = remaining.chars().next().unwrap_or_default();
    let has_cjk = is_cjk(last) || is_cjk(first);
    if !has_cjk
        && last.is_alphanumeric()
        && first.is_alphanumeric()
    {
        existing.push(' ');
    }
    existing.push_str(remaining);
}

fn append_transcript_delta(existing: &mut String, next: &str) -> String {
    let previous_len = existing.len();
    append_transcript(existing, next);
    existing[previous_len..].to_string()
}

pub(crate) fn uninserted_transcript<'a>(inserted: &str, complete: &'a str) -> Option<&'a str> {
    complete.strip_prefix(inserted)
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f
    )
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/voice.rs"));
}
