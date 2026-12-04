//! Bounded microphone capture and bridge voice upload.

use std::io::Cursor;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::bridge::{
    BridgeEndpoint, bridge_url, response_error, validate_response_protocol, versioned_request,
};
pub use yuos_agent_protocol::VoiceResponse;

pub const TARGET_RATE: u32 = 16_000;
pub const MAX_RECORDING_SECS: u64 = 120;
const MAX_SOURCE_RATE: u32 = 192_000;
const MAX_OUTPUT_SAMPLES: usize = TARGET_RATE as usize * MAX_RECORDING_SECS as usize;
const DICTATION_FRAME_MS: usize = 20;
const DICTATION_SILENCE_MS: usize = 600;
const DICTATION_MIN_CHUNK_MS: usize = 900;
const DICTATION_MAX_CHUNK_MS: usize = 12_000;
const DICTATION_FORCED_OVERLAP_MS: usize = 350;
const DICTATION_TAIL_MS: usize = 120;
const DICTATION_FORCED_PAUSE_MS: usize = 240;

#[derive(Debug, Clone, Copy)]
pub struct RecordingMetrics {
    pub elapsed: Duration,
    pub peak: f32,
}

#[derive(Debug)]
struct SharedMetrics {
    started: Instant,
    peak_bits: AtomicU32,
    samples: AtomicUsize,
    stream_error: Mutex<Option<String>>,
}

enum CaptureCommand {
    Finish,
    Cancel,
}

pub struct Recorder {
    stop_tx: Option<mpsc::Sender<CaptureCommand>>,
    join: Option<JoinHandle<Result<Vec<u8>>>>,
    metrics: Arc<SharedMetrics>,
    samples: Arc<Mutex<Vec<f32>>>,
    source_rate: u32,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Recorder")
            .field("metrics", &self.metrics())
            .finish_non_exhaustive()
    }
}

impl Recorder {
    pub fn start() -> Result<Self> {
        let (stop_tx, stop_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32>>();
        let metrics = Arc::new(SharedMetrics {
            started: Instant::now(),
            peak_bits: AtomicU32::new(0.0f32.to_bits()),
            samples: AtomicUsize::new(0),
            stream_error: Mutex::new(None),
        });
        let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
        let capture_metrics = Arc::clone(&metrics);
        let capture_samples = Arc::clone(&samples);
        let join = std::thread::Builder::new()
            .name("yuos-agent-ui:recorder".into())
            .spawn(move || {
                let failure_tx = ready_tx.clone();
                let result = run_capture(stop_rx, ready_tx, capture_metrics, capture_samples);
                if let Err(error) = &result {
                    let _ = failure_tx.send(Err(anyhow!(error.to_string())));
                }
                result
            })
            .context("spawn audio capture thread")?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(source_rate)) => Ok(Self {
                stop_tx: Some(stop_tx),
                join: Some(join),
                metrics,
                samples,
                source_rate,
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => match join.join() {
                Ok(Err(error)) => Err(error),
                Ok(Ok(_)) => Err(anyhow!("audio thread exited before reporting readiness")),
                Err(_) => Err(anyhow!("audio thread panicked")),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = stop_tx.send(CaptureCommand::Cancel);
                Err(anyhow!("audio thread did not signal readiness in time"))
            }
        }
    }

    pub fn snapshot_wav(&self, last_samples: usize, min_new_ms: u64) -> Result<Option<(usize, Vec<u8>)>> {
        if self.source_rate == 0 {
            return Ok(None);
        }
        let min_initial = (self.source_rate as u64 * 550 / 1000) as usize;
        let min_new = (self.source_rate as u64 * min_new_ms / 1000) as usize;
        let captured = {
            let guard = self.samples.lock().map_err(|_| anyhow!("samples lock poisoned"))?;
            if guard.len() < min_initial || guard.len().saturating_sub(last_samples) < min_new {
                return Ok(None);
            }
            let has_speech = guard.iter().any(|s| s.abs() >= 0.006);
            if !has_speech {
                return Ok(None);
            }
            guard.clone()
        };
        let count = captured.len();
        let resampled = resample_to_16k(&captured, self.source_rate)?;
        let wav = encode_wav(&resampled)?;
        Ok(Some((count, wav)))
    }

    pub fn snapshot_chunk_wav(&self, from_sample: usize) -> Result<Option<(usize, Vec<u8>)>> {
        let (next_sample, chunk) = {
            let guard = self.samples.lock().map_err(|_| anyhow!("samples lock poisoned"))?;
            if self.source_rate == 0
                || guard.len().saturating_sub(from_sample)
                    < self.source_rate as usize * DICTATION_MIN_CHUNK_MS / 1000
            {
                return Ok(None);
            }
            let Some((end_sample, next_sample)) =
                dictation_chunk_boundary(&guard, self.source_rate, from_sample)
            else {
                return Ok(None);
            };
            (next_sample, guard[from_sample..end_sample].to_vec())
        };
        let resampled = resample_to_16k(&chunk, self.source_rate)?;
        Ok(Some((next_sample, encode_wav(&resampled)?)))
    }

    pub fn metrics(&self) -> RecordingMetrics {
        RecordingMetrics {
            elapsed: self
                .metrics
                .started
                .elapsed()
                .min(Duration::from_secs(MAX_RECORDING_SECS)),
            peak: f32::from_bits(
                self.metrics
                    .peak_bits
                    .swap(0.0f32.to_bits(), Ordering::Relaxed),
            ),
        }
    }

    pub fn stream_error(&self) -> Option<String> {
        self.metrics.stream_error.lock().ok()?.clone()
    }

    pub fn stop(self) -> Result<Vec<u8>> {
        self.finish_capture()
    }

    pub fn stop_dictation(self) -> Result<Vec<Vec<u8>>> {
        let wav = self.finish_capture()?;
        let samples = decode_recorded_wav(&wav)?;
        Ok(if has_speech(&samples) { vec![wav] } else { Vec::new() })
    }

    pub fn stop_after_sample(
        self,
        from_sample: usize,
        fallback_to_full: bool,
    ) -> Result<(Vec<Vec<u8>>, bool)> {
        let source_rate = self.source_rate;
        let wav = self.finish_capture()?;
        if from_sample == 0 {
            return Ok((split_wav_from_source_sample(&wav, source_rate, 0)?, true));
        }
        let chunks = split_wav_from_source_sample(&wav, source_rate, from_sample)?;
        if chunks.is_empty() && fallback_to_full {
            return Ok((split_wav_from_source_sample(&wav, source_rate, 0)?, true));
        }
        Ok((chunks, false))
    }

    fn finish_capture(mut self) -> Result<Vec<u8>> {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(CaptureCommand::Finish);
        }
        let join = self
            .join
            .take()
            .ok_or_else(|| anyhow!("recorder already consumed"))?;
        join.join().map_err(|_| anyhow!("audio thread panicked"))?
    }

    pub fn cancel(mut self) -> Result<()> {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(CaptureCommand::Cancel);
        }
        let join = self
            .join
            .take()
            .ok_or_else(|| anyhow!("recorder already consumed"))?;
        join.join()
            .map_err(|_| anyhow!("audio thread panicked"))??;
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(CaptureCommand::Cancel);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run_capture(
    stop_rx: mpsc::Receiver<CaptureCommand>,
    ready_tx: mpsc::Sender<Result<u32>>,
    metrics: Arc<SharedMetrics>,
    samples: Arc<Mutex<Vec<f32>>>,
) -> Result<Vec<u8>> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow!("no default input device"))?;
    let supported = device
        .default_input_config()
        .context("query default input config")?;
    let sample_format = supported.sample_format();
    let source_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.into();
    let source_limit = source_rate.min(MAX_SOURCE_RATE) as usize * MAX_RECORDING_SECS as usize;
    if let Ok(mut guard) = samples.lock() {
        guard.reserve((source_rate as usize * 30).min(source_limit));
    }

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let samples = Arc::clone(&samples);
            let callback_metrics = Arc::clone(&metrics);
            let error_metrics = Arc::clone(&metrics);
            device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    collect_frames(
                        data,
                        channels,
                        source_limit,
                        &samples,
                        &callback_metrics,
                        |s| s,
                    )
                },
                move |error| set_stream_error(&error_metrics, error.to_string()),
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let samples = Arc::clone(&samples);
            let callback_metrics = Arc::clone(&metrics);
            let error_metrics = Arc::clone(&metrics);
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    collect_frames(
                        data,
                        channels,
                        source_limit,
                        &samples,
                        &callback_metrics,
                        |s| s as f32 / i16::MAX as f32,
                    )
                },
                move |error| set_stream_error(&error_metrics, error.to_string()),
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let samples = Arc::clone(&samples);
            let callback_metrics = Arc::clone(&metrics);
            let error_metrics = Arc::clone(&metrics);
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    collect_frames(
                        data,
                        channels,
                        source_limit,
                        &samples,
                        &callback_metrics,
                        |s| (s as f32 - 32_768.0) / 32_768.0,
                    )
                },
                move |error| set_stream_error(&error_metrics, error.to_string()),
                None,
            )
        }
        other => return Err(anyhow!("unsupported sample format: {other:?}")),
    }
    .context("build input stream")?;

    stream.play().context("start audio stream")?;
    let _ = ready_tx.send(Ok(source_rate));
    let finish = loop {
        match stop_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(CaptureCommand::Finish) => break true,
            Ok(CaptureCommand::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => break false,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if metrics.started.elapsed() >= Duration::from_secs(MAX_RECORDING_SECS)
            || metrics.samples.load(Ordering::Relaxed) >= source_limit
        {
            break true;
        }
        if metrics
            .stream_error
            .lock()
            .is_ok_and(|error| error.is_some())
        {
            break true;
        }
    };
    drop(stream);

    if !finish {
        return Ok(Vec::new());
    }

    if let Some(error) = metrics
        .stream_error
        .lock()
        .ok()
        .and_then(|error| error.clone())
    {
        return Err(anyhow!("audio stream error: {error}"));
    }
    let captured = std::mem::take(&mut *samples.lock().unwrap());
    let resampled = resample_to_16k(&captured, source_rate)?;
    encode_wav(&resampled)
}

fn dictation_chunk_boundary(
    samples: &[f32],
    source_rate: u32,
    from_sample: usize,
) -> Option<(usize, usize)> {
    if source_rate == 0 || from_sample >= samples.len() {
        return None;
    }
    let frame_samples = (source_rate as usize * DICTATION_FRAME_MS / 1000).max(1);
    let available = &samples[from_sample..];
    let max_samples = source_rate as usize * DICTATION_MAX_CHUNK_MS / 1000;
    let window = &available[..available.len().min(max_samples)];
    let frame_count = window.len() / frame_samples;
    if frame_count == 0 {
        return None;
    }
    let frame_rms: Vec<f32> = window[..frame_count * frame_samples]
        .chunks_exact(frame_samples)
        .map(|frame| {
            (frame.iter().map(|sample| sample * sample).sum::<f32>() / frame.len() as f32).sqrt()
        })
        .collect();
    let peak = frame_rms.iter().copied().fold(0.0f32, f32::max);
    if peak < 0.006 {
        return None;
    }
    let mut sorted_rms = frame_rms.clone();
    sorted_rms.sort_by(f32::total_cmp);
    let noise_floor = sorted_rms[sorted_rms.len() / 5];
    let threshold = (noise_floor * 2.5 + 0.002)
        .max(0.004)
        .min((peak * 0.6).max(0.004));
    let minimum_samples = source_rate as usize * DICTATION_MIN_CHUNK_MS / 1000;
    let silence_samples = source_rate as usize * DICTATION_SILENCE_MS / 1000;
    let tail_samples = source_rate as usize * DICTATION_TAIL_MS / 1000;
    let mut silence_start = None;
    for (index, rms) in frame_rms.iter().enumerate() {
        if *rms < threshold {
            silence_start.get_or_insert(index);
        } else if let Some(start) = silence_start.take() {
            let silence_len = (index - start) * frame_samples;
            let speech_end = start * frame_samples;
            if speech_end >= minimum_samples && silence_len >= silence_samples {
                let end = (speech_end + tail_samples).min(window.len());
                let boundary = from_sample + end;
                return Some((boundary, boundary));
            }
        }
    }

    if let Some(start) = silence_start {
        let speech_end = start * frame_samples;
        let silence_len = window.len().saturating_sub(speech_end);
        if speech_end >= minimum_samples && silence_len >= silence_samples {
            let end = (speech_end + tail_samples).min(window.len());
            let boundary = from_sample + end;
            return Some((boundary, boundary));
        }
    }

    if available.len() < max_samples {
        return None;
    }

    if let Some(start) = silence_start {
        let speech_end = start * frame_samples;
        if speech_end >= minimum_samples
            && window.len().saturating_sub(speech_end)
                >= source_rate as usize * DICTATION_FORCED_PAUSE_MS / 1000
        {
            let end = (speech_end + tail_samples).min(window.len());
            let boundary = from_sample + end;
            return Some((boundary, boundary));
        }
    }

    let overlap_samples = source_rate as usize * DICTATION_FORCED_OVERLAP_MS / 1000;
    let boundary = from_sample + window.len();
    Some((boundary, boundary.saturating_sub(overlap_samples)))
}

fn split_wav_from_source_sample(
    wav: &[u8],
    source_rate: u32,
    from_sample: usize,
) -> Result<Vec<Vec<u8>>> {
    if source_rate == 0 {
        return Err(anyhow!("invalid input sample rate"));
    }
    let samples = decode_recorded_wav(wav)?;
    let speech: Vec<f32> = samples
        .iter()
        .map(|sample| *sample as f32 / i16::MAX as f32)
        .collect();
    let start = ((from_sample as u128 * TARGET_RATE as u128) / source_rate as u128)
        .min(speech.len() as u128) as usize;
    let mut cursor = start;
    let mut chunks = Vec::new();
    while let Some((end, next)) = dictation_chunk_boundary(&speech, TARGET_RATE, cursor) {
        if end <= cursor || end > speech.len() || next <= cursor {
            break;
        }
        let samples = resample_to_16k(&speech[cursor..end], TARGET_RATE)?;
        chunks.push(encode_wav(&samples)?);
        cursor = next;
    }
    if has_speech(&samples[cursor..]) {
        chunks.push(encode_wav(&samples[cursor..])?);
    }
    Ok(chunks)
}

fn decode_recorded_wav(wav: &[u8]) -> Result<Vec<i16>> {
    let reader = hound::WavReader::new(Cursor::new(wav)).context("read recorded WAV")?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.sample_rate != TARGET_RATE {
        return Err(anyhow!("recorded WAV has an unexpected format"));
    }
    reader
        .into_samples::<i16>()
        .collect::<std::result::Result<_, _>>()
        .context("decode recorded WAV")
}

fn has_speech(samples: &[i16]) -> bool {
    let frame_samples = (TARGET_RATE as usize * DICTATION_FRAME_MS / 1000).max(1);
    samples.chunks(frame_samples).any(|frame| {
        let sum = frame
            .iter()
            .map(|&sample| {
                let normalized = sample as f32 / i16::MAX as f32;
                normalized * normalized
            })
            .sum::<f32>();
        (sum / frame.len() as f32).sqrt() >= 0.006
    })
}

fn collect_frames<T: Copy>(
    data: &[T],
    channels: usize,
    limit: usize,
    samples: &Arc<Mutex<Vec<f32>>>,
    metrics: &Arc<SharedMetrics>,
    convert: impl Fn(T) -> f32,
) {
    let mut output = samples.lock().unwrap();
    if output.len() >= limit {
        return;
    }
    let mut peak = 0.0f32;
    for frame in data.chunks(channels) {
        if output.len() >= limit || frame.len() < channels {
            break;
        }
        let mono = frame.iter().copied().map(&convert).sum::<f32>() / channels as f32;
        let mono = mono.clamp(-1.0, 1.0);
        peak = peak.max(mono.abs());
        output.push(mono);
    }
    metrics.samples.store(output.len(), Ordering::Relaxed);
    metrics.peak_bits.store(peak.to_bits(), Ordering::Relaxed);
}

fn set_stream_error(metrics: &SharedMetrics, error: String) {
    if let Ok(mut slot) = metrics.stream_error.lock() {
        *slot = Some(error);
    }
}

fn resample_to_16k(input: &[f32], source_rate: u32) -> Result<Vec<i16>> {
    if source_rate == 0 {
        return Err(anyhow!("invalid input sample rate"));
    }
    if input.is_empty() {
        return Err(anyhow!("no audio samples captured"));
    }

    let mut filtered = Vec::new();
    let source = if source_rate > TARGET_RATE {
        let window = ((source_rate as f64 / TARGET_RATE as f64).ceil() as usize).max(2);
        filtered.reserve(input.len());
        let mut sum = 0.0f64;
        for (index, sample) in input.iter().copied().enumerate() {
            sum += sample as f64;
            if index >= window {
                sum -= input[index - window] as f64;
            }
            filtered.push((sum / (index + 1).min(window) as f64) as f32);
        }
        filtered.as_slice()
    } else {
        input
    };

    let output_len = ((source.len() as u64 * TARGET_RATE as u64) / source_rate as u64)
        .max(1)
        .min(MAX_OUTPUT_SAMPLES as u64) as usize;
    let step = source_rate as f64 / TARGET_RATE as f64;
    let mut output = Vec::with_capacity(output_len);
    for index in 0..output_len {
        let position = index as f64 * step;
        let left = position.floor() as usize;
        let right = (left + 1).min(source.len() - 1);
        let fraction = (position - left as f64) as f32;
        let sample =
            source[left.min(source.len() - 1)] * (1.0 - fraction) + source[right] * fraction;
        output.push((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
    }
    if output.is_empty() {
        return Err(anyhow!("no audio samples captured"));
    }
    Ok(output)
}

fn encode_wav(samples: &[i16]) -> Result<Vec<u8>> {
    if samples.is_empty() {
        return Err(anyhow!("no audio samples captured"));
    }
    if samples.len() > MAX_OUTPUT_SAMPLES {
        return Err(anyhow!("recording exceeds the 120 second limit"));
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).context("create WAV writer")?;
        for sample in samples {
            writer.write_sample(*sample).context("write WAV sample")?;
        }
        writer.finalize().context("finalize WAV")?;
    }
    Ok(cursor.into_inner())
}

pub async fn warmup(endpoint: Option<BridgeEndpoint>) -> Option<BridgeEndpoint> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let active = match endpoint {
        Some(ep) => ep,
        None => crate::bridge::ensure_bridge_endpoint().await.ok()?,
    };
    let send = |ep: &BridgeEndpoint| {
        let url = bridge_url(ep, "/api/voice/warmup");
        versioned_request(client.post(&url), ep).map(|(req, _)| req.bearer_auth(&ep.token).send())
    };
    let needs_refresh = match send(&active) {
        Ok(fut) => match fut.await {
            Ok(resp) => resp.status() == reqwest::StatusCode::UNAUTHORIZED,
            Err(_) => true,
        },
        Err(_) => true,
    };
    if !needs_refresh {
        return Some(active);
    }
    let fresh = crate::bridge::ensure_bridge_endpoint().await.ok()?;
    if let Ok(fut) = send(&fresh) {
        let _ = fut.await;
    }
    Some(fresh)
}

async fn send_upload(
    client: &reqwest::Client,
    endpoint: &BridgeEndpoint,
    wav: Vec<u8>,
) -> std::result::Result<VoiceResponse, (anyhow::Error, bool)> {
    let url = bridge_url(endpoint, "/api/voice/upload");
    let (request_builder, selected) = versioned_request(client.post(&url), endpoint)
        .map_err(|error| (error, false))?;
    let response = request_builder
        .bearer_auth(&endpoint.token)
        .header("Content-Type", "audio/wav")
        .body(wav)
        .send()
        .await
        .map_err(|error| {
            let retryable = error.is_connect() || error.is_request();
            (anyhow::Error::from(error).context("POST /api/voice/upload"), retryable)
        })?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        let error = response_error(response, &url).await;
        return Err((error, true));
    }
    validate_response_protocol(&response, selected).map_err(|error| (error, false))?;
    if !response.status().is_success() {
        return Err((response_error(response, &url).await, false));
    }
    response
        .json::<VoiceResponse>()
        .await
        .context("decode voice upload response")
        .map_err(|error| (error, false))
}

pub async fn upload(
    endpoint: Option<BridgeEndpoint>,
    wav: Vec<u8>,
) -> Result<(VoiceResponse, BridgeEndpoint)> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(135))
        .build()
        .context("build voice upload client")?;
    let active = match endpoint {
        Some(ep) => ep,
        None => crate::bridge::ensure_bridge_endpoint().await?,
    };
    match send_upload(&client, &active, wav.clone()).await {
        Ok(resp) => Ok((resp, active)),
        Err((_err, true)) => {
            let fresh = crate::bridge::ensure_bridge_endpoint().await?;
            let resp = send_upload(&client, &fresh, wav)
                .await
                .map_err(|(error, _)| error)?;
            Ok((resp, fresh))
        }
        Err((err, false)) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/recorder.rs"
    ));
}
