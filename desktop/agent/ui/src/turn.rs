//! Pipecat turn detection for Live Voice: Silero VAD + Smart Turn v3.
//!
//! Ports pipecat/audio/vad/{vad_analyzer,silero}.py, pipecat/audio/volume.py,
//! pipecat/audio/turn/smart_turn/{base_smart_turn,local_smart_turn_v3,
//! _whisper_features}.py with Pipecat's default parameters. Audio is 16 kHz
//! mono f32 in [-1, 1].

use std::path::PathBuf;
use std::sync::OnceLock;

use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

pub const SAMPLE_RATE: usize = 16_000;

static SILERO_MODEL: &[u8] = include_bytes!("../resources/turn/silero_vad.onnx");
static SMART_TURN_MODEL: &[u8] = include_bytes!("../resources/turn/smart-turn-v3.2-cpu.onnx");

fn environment() -> Result<&'static ort::environment::Environment, String> {
    static ENVIRONMENT: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENVIRONMENT
        .get_or_init(|| {
            let library = onnxruntime_library()
                .ok_or_else(|| "sherpa-onnx engine with ONNX Runtime is not installed".to_string())?;
            ort::init_from(&library)
                .map_err(|error| format!("load {}: {error}", library.display()))?
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// ONNX Runtime shipped with the active managed sherpa-onnx engine.
fn onnxruntime_library() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    [
        home.join(".local/share/yuos/engines"),
        PathBuf::from("/var/lib/yuos/engines"),
    ]
    .into_iter()
    .find_map(|root| {
        let index = std::fs::read_to_string(root.join("engines.json")).ok()?;
        let index = serde_json::from_str::<serde_json::Value>(&index).ok()?;
        let active = index.pointer("/engines/sherpa-onnx/active")?.as_str()?;
        let library = root.join("sherpa-onnx").join(active).join("lib/libonnxruntime.so");
        library.is_file().then_some(library)
    })
}

fn session(model: &[u8], intra_threads: usize) -> Result<Session, String> {
    let error = |error: ort::Error<_>| error.to_string();
    Session::builder(environment()?)
        .map_err(|error| error.to_string())?
        .with_parallel_execution(false)
        .map_err(error)?
        .with_inter_threads(1)
        .map_err(error)?
        .with_intra_threads(intra_threads)
        .map_err(error)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(error)?
        .commit_from_memory(model)
        .map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// Silero VAD (pipecat/audio/vad/silero.py)

const SILERO_WINDOW: usize = 512;
const SILERO_CONTEXT: usize = 64;
const MODEL_RESET_INTERVAL_SECS: usize = 2;
const MODEL_RESET_MAX_CONFIDENCE: f32 = 0.1;
const MODEL_RESET_LOW_CONFIDENCE_WINDOWS: usize = 5;

struct SileroModel {
    session: Session,
    state: Vec<f32>,
    context: Vec<f32>,
}

impl SileroModel {
    fn new() -> Result<Self, String> {
        let mut model = Self {
            session: session(SILERO_MODEL, 1)?,
            state: Vec::new(),
            context: Vec::new(),
        };
        model.reset_states();
        Ok(model)
    }

    fn reset_states(&mut self) {
        self.state = vec![0.0; 2 * 128];
        self.context = vec![0.0; SILERO_CONTEXT];
    }

    fn confidence(&mut self, window: &[f32]) -> Result<f32, String> {
        let mut input = Vec::with_capacity(SILERO_CONTEXT + SILERO_WINDOW);
        input.extend_from_slice(&self.context);
        input.extend_from_slice(window);
        self.context = input[input.len() - SILERO_CONTEXT..].to_vec();
        let error = |error: ort::Error| error.to_string();
        let input = Tensor::from_array(([1usize, input.len()], input)).map_err(error)?;
        let state = Tensor::from_array(([2usize, 1, 128], self.state.clone())).map_err(error)?;
        let sr = Tensor::from_array(((), vec![SAMPLE_RATE as i64])).map_err(error)?;
        let outputs = self
            .session
            .run(ort::inputs!["input" => input, "state" => state, "sr" => sr])
            .map_err(error)?;
        let (_, confidence) = outputs[0].try_extract_tensor::<f32>().map_err(error)?;
        let (_, state) = outputs[1].try_extract_tensor::<f32>().map_err(error)?;
        let confidence = confidence[0];
        self.state = state.to_vec();
        Ok(confidence)
    }
}

// ---------------------------------------------------------------------------
// Volume (pipecat/audio/volume.py + calculate_audio_volume, ITU-R BS.1770)

const VOLUME_WINDOW_SAMPLES: usize = SAMPLE_RATE * 4 / 10;

struct VolumeTracker {
    buffer: Vec<f32>,
    volume: Option<f32>,
}

impl VolumeTracker {
    fn new() -> Self {
        Self {
            buffer: Vec::with_capacity(VOLUME_WINDOW_SAMPLES),
            volume: Some(0.0),
        }
    }

    fn update(&mut self, audio: &[f32]) {
        self.buffer.extend_from_slice(audio);
        if self.buffer.len() > VOLUME_WINDOW_SAMPLES {
            self.buffer.drain(..self.buffer.len() - VOLUME_WINDOW_SAMPLES);
        }
        if self.buffer.len() == VOLUME_WINDOW_SAMPLES {
            self.volume = None;
        }
    }

    fn volume(&mut self) -> f32 {
        *self.volume.get_or_insert_with(|| {
            let level = integrated_loudness(&self.buffer);
            ((level + 110.0) / 100.0).clamp(0.0, 1.0)
        })
    }
}

/// BS.1770 integrated loudness (LUFS) of exactly one 400 ms gating block.
fn integrated_loudness(audio: &[f32]) -> f32 {
    let fs = SAMPLE_RATE as f64;
    // K-weighting pre-filter (high shelf) and RLB high-pass, as in libebur128.
    let f0 = 1681.974450955533;
    let gain = 3.999843853973347;
    let q = 0.7071752369554196;
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let pb = [
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
    ];
    let pa = [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    let f0 = 38.13547087602444;
    let q = 0.5003270373238773;
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let rb = [1.0, -2.0, 1.0];
    let ra = [
        1.0,
        2.0 * (k * k - 1.0) / (1.0 + k / q + k * k),
        (1.0 - k / q + k * k) / (1.0 + k / q + k * k),
    ];
    let b = [
        pb[0] * rb[0],
        pb[0] * rb[1] + pb[1] * rb[0],
        pb[0] * rb[2] + pb[1] * rb[1] + pb[2] * rb[0],
        pb[1] * rb[2] + pb[2] * rb[1],
        pb[2] * rb[2],
    ];
    let a = [
        pa[0] * ra[0],
        pa[0] * ra[1] + pa[1] * ra[0],
        pa[0] * ra[2] + pa[1] * ra[1] + pa[2] * ra[0],
        pa[1] * ra[2] + pa[2] * ra[1],
        pa[2] * ra[2],
    ];
    let mut v = [0.0f64; 5];
    let mut energy = 0.0f64;
    for &sample in audio {
        v[0] = sample as f64 - a[1] * v[1] - a[2] * v[2] - a[3] * v[3] - a[4] * v[4];
        let out = b[0] * v[0] + b[1] * v[1] + b[2] * v[2] + b[3] * v[3] + b[4] * v[4];
        v.copy_within(0..4, 1);
        energy += out * out;
    }
    let energy = energy / audio.len().max(1) as f64;
    let loudness = -0.691 + 10.0 * energy.log10();
    if loudness < -70.0 {
        f32::NEG_INFINITY
    } else {
        loudness as f32
    }
}

// ---------------------------------------------------------------------------
// VAD state machine (pipecat/audio/vad/vad_analyzer.py)

const VAD_CONFIDENCE: f32 = 0.7;
const VAD_MIN_VOLUME: f32 = 0.6;
pub const VAD_START_SECS: f64 = 0.2;
const VAD_STOP_SECS: f64 = 0.2;
const VOLUME_SMOOTHING: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VadState {
    Quiet,
    Starting,
    Speaking,
    Stopping,
}

pub struct Vad {
    model: SileroModel,
    buffer: Vec<f32>,
    volume: VolumeTracker,
    prev_volume: f32,
    start_frames: usize,
    stop_frames: usize,
    starting_count: usize,
    stopping_count: usize,
    state: VadState,
    windows_since_reset: usize,
    low_confidence_windows: usize,
}

impl Vad {
    pub fn new() -> Result<Self, String> {
        let window_secs = SILERO_WINDOW as f64 / SAMPLE_RATE as f64;
        Ok(Self {
            model: SileroModel::new()?,
            buffer: Vec::new(),
            volume: VolumeTracker::new(),
            prev_volume: 0.0,
            start_frames: (VAD_START_SECS / window_secs).round() as usize,
            stop_frames: (VAD_STOP_SECS / window_secs).round() as usize,
            starting_count: 0,
            stopping_count: 0,
            state: VadState::Quiet,
            windows_since_reset: 0,
            low_confidence_windows: 0,
        })
    }

    /// Forget all audio, as if newly created (used when the mic is unmuted).
    pub fn reset(&mut self) {
        self.model.reset_states();
        self.buffer.clear();
        self.volume = VolumeTracker::new();
        self.prev_volume = 0.0;
        self.starting_count = 0;
        self.stopping_count = 0;
        self.state = VadState::Quiet;
        self.windows_since_reset = 0;
        self.low_confidence_windows = 0;
    }

    pub fn analyze(&mut self, audio: &[f32]) -> VadState {
        self.buffer.extend_from_slice(audio);
        if self.buffer.len() < SILERO_WINDOW {
            return self.state;
        }
        while self.buffer.len() >= SILERO_WINDOW {
            // Pipecat analyzes int16 PCM; quantize the same way.
            let window: Vec<f32> = self
                .buffer
                .drain(..SILERO_WINDOW)
                .map(|sample| (sample * 32768.0).round().clamp(-32768.0, 32767.0) / 32768.0)
                .collect();
            let confidence = self.voice_confidence(&window);
            self.volume.update(&window);
            let volume = VOLUME_SMOOTHING * self.volume.volume()
                + (1.0 - VOLUME_SMOOTHING) * self.prev_volume;
            self.prev_volume = volume;
            let speaking = confidence >= VAD_CONFIDENCE && volume >= VAD_MIN_VOLUME;
            match (speaking, self.state) {
                (true, VadState::Quiet) => {
                    self.state = VadState::Starting;
                    self.starting_count = 1;
                }
                (true, VadState::Starting) => self.starting_count += 1,
                (true, VadState::Stopping) => {
                    self.state = VadState::Speaking;
                    self.stopping_count = 0;
                }
                (false, VadState::Starting) => {
                    self.state = VadState::Quiet;
                    self.starting_count = 0;
                }
                (false, VadState::Speaking) => {
                    self.state = VadState::Stopping;
                    self.stopping_count = 1;
                }
                (false, VadState::Stopping) => self.stopping_count += 1,
                _ => {}
            }
        }
        if self.state == VadState::Starting && self.starting_count >= self.start_frames {
            self.state = VadState::Speaking;
            self.starting_count = 0;
        }
        if self.state == VadState::Stopping && self.stopping_count >= self.stop_frames {
            self.state = VadState::Quiet;
            self.stopping_count = 0;
        }
        self.state
    }

    fn voice_confidence(&mut self, window: &[f32]) -> f32 {
        let confidence = match self.model.confidence(window) {
            Ok(confidence) => confidence,
            Err(error) => {
                tracing::error!("Silero VAD failed: {error}");
                return 0.0;
            }
        };
        self.windows_since_reset += 1;
        if confidence < MODEL_RESET_MAX_CONFIDENCE {
            self.low_confidence_windows += 1;
        } else {
            self.low_confidence_windows = 0;
        }
        if self.windows_since_reset * SILERO_WINDOW >= MODEL_RESET_INTERVAL_SECS * SAMPLE_RATE
            && self.state == VadState::Quiet
            && self.low_confidence_windows >= MODEL_RESET_LOW_CONFIDENCE_WINDOWS
        {
            self.model.reset_states();
            self.windows_since_reset = 0;
        }
        confidence
    }
}

// ---------------------------------------------------------------------------
// Smart Turn v3 (pipecat/audio/turn/smart_turn/*.py)

const SMART_TURN_STOP_SECS: f64 = 3.0;
const SMART_TURN_PRE_SPEECH_MS: f64 = 500.0;
const SMART_TURN_MAX_DURATION_SECS: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndOfTurn {
    Complete,
    Incomplete,
}

pub struct SmartTurn {
    session: Session,
    /// (capture time in seconds, audio) chunks, like Pipecat's `_audio_buffer`.
    buffer: Vec<(f64, Vec<f32>)>,
    speech_triggered: bool,
    silence_ms: f64,
    speech_start_time: f64,
    vad_start_secs: f64,
}

impl SmartTurn {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            session: session(SMART_TURN_MODEL, 1)?,
            buffer: Vec::new(),
            speech_triggered: false,
            silence_ms: 0.0,
            speech_start_time: 0.0,
            vad_start_secs: 0.0,
        })
    }

    pub fn update_vad_start_secs(&mut self, secs: f64) {
        self.vad_start_secs = secs;
    }

    /// `now` is a monotonic time in seconds for the chunk's arrival.
    pub fn append_audio(&mut self, now: f64, audio: &[f32], is_speech: bool) -> EndOfTurn {
        self.buffer.push((now, audio.to_vec()));
        let mut state = EndOfTurn::Incomplete;
        if is_speech {
            self.silence_ms = 0.0;
            self.speech_triggered = true;
            if self.speech_start_time == 0.0 {
                self.speech_start_time = now;
            }
        } else if self.speech_triggered {
            self.silence_ms += audio.len() as f64 / (SAMPLE_RATE as f64 / 1000.0);
            if self.silence_ms >= SMART_TURN_STOP_SECS * 1000.0 {
                state = EndOfTurn::Complete;
                self.clear_with(state);
            }
        } else {
            let max_buffer_time =
                SMART_TURN_PRE_SPEECH_MS / 1000.0 + SMART_TURN_STOP_SECS + SMART_TURN_MAX_DURATION_SECS;
            let keep_from = self
                .buffer
                .iter()
                .position(|(time, _)| *time >= now - max_buffer_time)
                .unwrap_or(self.buffer.len());
            self.buffer.drain(..keep_from);
        }
        state
    }

    pub fn analyze_end_of_turn(&mut self) -> EndOfTurn {
        let state = self.process_speech_segment();
        if state == EndOfTurn::Complete {
            self.clear_with(state);
        }
        state
    }

    pub fn clear(&mut self) {
        self.clear_with(EndOfTurn::Complete);
    }

    fn clear_with(&mut self, state: EndOfTurn) {
        self.speech_triggered = state == EndOfTurn::Incomplete;
        self.buffer.clear();
        self.speech_start_time = 0.0;
        self.silence_ms = 0.0;
    }

    fn process_speech_segment(&mut self) -> EndOfTurn {
        if self.buffer.is_empty() {
            return EndOfTurn::Incomplete;
        }
        let pre_speech_ms = SMART_TURN_PRE_SPEECH_MS + self.vad_start_secs * 1000.0;
        let start_time = self.speech_start_time - pre_speech_ms / 1000.0;
        let start = self
            .buffer
            .iter()
            .position(|(time, _)| *time >= start_time)
            .unwrap_or(0);
        let mut segment: Vec<f32> = self.buffer[start..]
            .iter()
            .flat_map(|(_, chunk)| chunk.iter().copied())
            .collect();
        let max_samples = (SMART_TURN_MAX_DURATION_SECS * SAMPLE_RATE as f64) as usize;
        if segment.len() > max_samples {
            segment.drain(..segment.len() - max_samples);
        }
        if segment.is_empty() {
            return EndOfTurn::Incomplete;
        }
        match self.predict_endpoint(&segment) {
            Ok(probability) if probability > 0.5 => EndOfTurn::Complete,
            Ok(_) => EndOfTurn::Incomplete,
            Err(error) => {
                tracing::error!("Smart Turn failed: {error}");
                EndOfTurn::Incomplete
            }
        }
    }

    fn predict_endpoint(&mut self, audio: &[f32]) -> Result<f32, String> {
        let max_samples = 8 * SAMPLE_RATE;
        let mut padded = vec![0.0f32; max_samples.saturating_sub(audio.len())];
        padded.extend_from_slice(&audio[audio.len().saturating_sub(max_samples)..]);
        let features = whisper_log_mel(&padded);
        let error = |error: ort::Error| error.to_string();
        let input = Tensor::from_array(([1usize, WHISPER_MELS, WHISPER_FRAMES], features))
            .map_err(error)?;
        let outputs = self
            .session
            .run(ort::inputs!["input_features" => input])
            .map_err(error)?;
        let (_, probability) = outputs[0].try_extract_tensor::<f32>().map_err(error)?;
        Ok(probability[0])
    }
}

const WHISPER_N_FFT: usize = 400;
const WHISPER_HOP: usize = 160;
const WHISPER_MELS: usize = 80;
const WHISPER_FRAMES: usize = 800;
const WHISPER_BINS: usize = WHISPER_N_FFT / 2 + 1;

struct WhisperTables {
    window: Vec<f64>,
    cos: Vec<f64>,
    sin: Vec<f64>,
    mel_filters: Vec<f64>,
}

fn whisper_tables() -> &'static WhisperTables {
    static TABLES: OnceLock<WhisperTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        use std::f64::consts::PI;
        let n = WHISPER_N_FFT;
        // np.hanning(n + 1)[:-1]
        let window = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos())
            .collect();
        let mut cos = Vec::with_capacity(WHISPER_BINS * n);
        let mut sin = Vec::with_capacity(WHISPER_BINS * n);
        for k in 0..WHISPER_BINS {
            for t in 0..n {
                let angle = 2.0 * PI * ((k * t) % n) as f64 / n as f64;
                cos.push(angle.cos());
                sin.push(angle.sin());
            }
        }
        WhisperTables {
            window,
            cos,
            sin,
            mel_filters: mel_filterbank(),
        }
    })
}

fn hertz_to_mel(freq: f64) -> f64 {
    let logstep = 27.0 / 6.4f64.ln();
    if freq >= 1000.0 {
        15.0 + (freq / 1000.0).ln() * logstep
    } else {
        3.0 * freq / 200.0
    }
}

fn mel_to_hertz(mel: f64) -> f64 {
    let logstep = 6.4f64.ln() / 27.0;
    if mel >= 15.0 {
        1000.0 * (logstep * (mel - 15.0)).exp()
    } else {
        200.0 * mel / 3.0
    }
}

/// Slaney-normalized mel filterbank, row-major (bins, mels).
fn mel_filterbank() -> Vec<f64> {
    let mel_min = hertz_to_mel(0.0);
    let mel_max = hertz_to_mel(SAMPLE_RATE as f64 / 2.0);
    let points = WHISPER_MELS + 2;
    let filter_freqs: Vec<f64> = (0..points)
        .map(|i| mel_to_hertz(mel_min + (mel_max - mel_min) * i as f64 / (points - 1) as f64))
        .collect();
    let mut filters = vec![0.0; WHISPER_BINS * WHISPER_MELS];
    for bin in 0..WHISPER_BINS {
        let fft_freq = (SAMPLE_RATE / 2) as f64 * bin as f64 / (WHISPER_BINS - 1) as f64;
        for mel in 0..WHISPER_MELS {
            let down = -(filter_freqs[mel] - fft_freq) / (filter_freqs[mel + 1] - filter_freqs[mel]);
            let up = (filter_freqs[mel + 2] - fft_freq) / (filter_freqs[mel + 2] - filter_freqs[mel + 1]);
            let enorm = 2.0 / (filter_freqs[mel + 2] - filter_freqs[mel]);
            filters[bin * WHISPER_MELS + mel] = down.min(up).max(0.0) * enorm;
        }
    }
    filters
}

/// Whisper log-mel features (80 x 800, row-major) of exactly 8 s of audio.
fn whisper_log_mel(audio: &[f32]) -> Vec<f32> {
    let tables = whisper_tables();
    let len = audio.len() as f64;
    let mean = audio.iter().map(|&x| x as f64).sum::<f64>() / len;
    let variance = audio.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>() / len;
    let scale = (variance as f32 + 1e-7).sqrt();
    let x: Vec<f64> = audio
        .iter()
        .map(|&sample| ((sample - mean as f32) / scale) as f64)
        .collect();
    let pad = WHISPER_N_FFT / 2;
    let reflect = |index: isize| -> f64 {
        let n = x.len() as isize;
        let index = if index < 0 {
            -index
        } else if index >= n {
            2 * (n - 1) - index
        } else {
            index
        };
        x[index as usize]
    };
    let mut log_spec = vec![0.0f64; WHISPER_MELS * WHISPER_FRAMES];
    let mut frame = vec![0.0f64; WHISPER_N_FFT];
    let mut power = vec![0.0f64; WHISPER_BINS];
    for f in 0..WHISPER_FRAMES {
        let start = (f * WHISPER_HOP) as isize - pad as isize;
        for (t, value) in frame.iter_mut().enumerate() {
            *value = reflect(start + t as isize) * tables.window[t];
        }
        for (k, value) in power.iter_mut().enumerate() {
            let cos = &tables.cos[k * WHISPER_N_FFT..(k + 1) * WHISPER_N_FFT];
            let sin = &tables.sin[k * WHISPER_N_FFT..(k + 1) * WHISPER_N_FFT];
            let (mut re, mut im) = (0.0, 0.0);
            for t in 0..WHISPER_N_FFT {
                re += frame[t] * cos[t];
                im -= frame[t] * sin[t];
            }
            *value = re * re + im * im;
        }
        for mel in 0..WHISPER_MELS {
            let energy: f64 = (0..WHISPER_BINS)
                .map(|bin| tables.mel_filters[bin * WHISPER_MELS + mel] * power[bin])
                .sum();
            log_spec[mel * WHISPER_FRAMES + f] = energy.max(1e-10).log10();
        }
    }
    let max = log_spec.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    log_spec
        .into_iter()
        .map(|value| ((value.max(max - 8.0) + 4.0) / 4.0) as f32)
        .collect()
}
