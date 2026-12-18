//! On-device voice trigger: open-vocabulary keyword spotting plus speaker
//! verification, the two-stage design of "Hey Siri" / Voice Match.
//!
//! Stage 1 is the sherpa-onnx streaming Zipformer transducer KWS (zh + en,
//! 3M params) with the user-chosen name encoded as pinyin / CMU phone tokens.
//! Stage 2 extracts a CAM++ speaker embedding of the detected phrase and
//! compares it with the enrolled profile (mean cosine, as in Personalized
//! Hey Siri). Both run through the sherpa-onnx C API of the managed engine.
//! Audio is 16 kHz mono f32.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CStr, CString, c_char};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) const SAMPLE_RATE: usize = 16_000;
/// Mean cosine score against the enrolled profile required to wake.
pub(crate) const SPEAKER_THRESHOLD: f32 = 0.45;
const KWS_THRESHOLD: f32 = 0.25;
const KWS_SCORE: f32 = 1.0;
const RING_SECS: usize = 4;
/// Audio kept before the first keyword token for the speaker embedding.
const LEAD_SECS: f32 = 0.25;
/// Longest observed delay from the last keyword token to the trigger. Token
/// spacing is reliable, but the absolute timestamp origin drifts after a
/// stream reset, so the phrase is located relative to the trigger.
const TRIGGER_DELAY_SECS: f32 = 0.55;

static KWS_ENCODER: &[u8] =
    include_bytes!("../../resources/wake/encoder-epoch-13-avg-2-chunk-16-left-64.int8.onnx");
static KWS_DECODER: &[u8] =
    include_bytes!("../../resources/wake/decoder-epoch-13-avg-2-chunk-16-left-64.onnx");
static KWS_JOINER: &[u8] =
    include_bytes!("../../resources/wake/joiner-epoch-13-avg-2-chunk-16-left-64.int8.onnx");
static KWS_TOKENS: &str = include_str!("../../resources/wake/tokens.txt");
static EN_LEXICON: &str = include_str!("../../resources/wake/en.phone");
static SPEAKER_MODEL: &[u8] = include_bytes!(
    "../../resources/wake/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx"
);

// ---------------------------------------------------------------------------
// Wake phrase → model tokens

const PINYIN_INITIALS: [&str; 23] = [
    "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "r",
    "z", "c", "s", "y", "w",
];

fn vocabulary() -> &'static HashSet<&'static str> {
    static VOCAB: OnceLock<HashSet<&'static str>> = OnceLock::new();
    VOCAB.get_or_init(|| {
        KWS_TOKENS
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect()
    })
}

fn lexicon() -> &'static HashMap<&'static str, &'static str> {
    static LEXICON: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    LEXICON.get_or_init(|| {
        let mut map = HashMap::new();
        for line in EN_LEXICON.lines() {
            if let Some((word, phones)) = line.split_once(' ') {
                map.entry(word).or_insert(phones.trim());
            }
        }
        map
    })
}

fn push_english(word: &mut String, tokens: &mut Vec<String>) -> Result<(), String> {
    if word.is_empty() {
        return Ok(());
    }
    let upper = word.to_uppercase();
    let phones = lexicon()
        .get(upper.as_str())
        .ok_or_else(|| format!("Unknown word \"{word}\""))?;
    tokens.extend(phones.split_whitespace().map(str::to_string));
    word.clear();
    Ok(())
}

/// Model tokens for a name: Chinese characters become pinyin initial + tonal
/// final, English words CMU phones.
pub(crate) fn name_tokens(name: &str) -> Result<Vec<String>, String> {
    use pinyin::ToPinyin;
    let mut tokens = Vec::new();
    let mut word = String::new();
    for ch in name.chars() {
        if let Some(pinyin) = ch.to_pinyin() {
            push_english(&mut word, &mut tokens)?;
            let syllable = pinyin.with_tone();
            let initial = PINYIN_INITIALS
                .iter()
                .find(|initial| syllable.starts_with(**initial))
                .copied()
                .unwrap_or("");
            if !initial.is_empty() {
                tokens.push(initial.to_string());
            }
            tokens.push(syllable[initial.len()..].to_string());
        } else if ch.is_ascii_alphabetic() || ch == '\'' {
            word.push(ch);
        } else if ch.is_whitespace() || ch.is_ascii_punctuation() {
            push_english(&mut word, &mut tokens)?;
        } else {
            return Err(format!("Unsupported character \"{ch}\""));
        }
    }
    push_english(&mut word, &mut tokens)?;
    if let Some(token) = tokens.iter().find(|token| !vocabulary().contains(token.as_str())) {
        return Err(format!("Unsupported sound \"{token}\""));
    }
    Ok(tokens)
}

/// KWS keyword lines for "Hey <name>", accepting both English "Hey" and "嘿".
pub(crate) fn wake_keywords(name: &str) -> Result<String, String> {
    let tokens = name_tokens(name)?;
    if tokens.is_empty() {
        return Err("Enter a name".into());
    }
    let name = tokens.join(" ");
    Ok(format!("HH EY1 {name} @HEY\nh ēi {name} @HEI"))
}

// ---------------------------------------------------------------------------
// sherpa-onnx C API

#[repr(C)]
struct FeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct TransducerConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct ParaformerConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SingleModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct OnlineModelConfig {
    transducer: TransducerConfig,
    paraformer: ParaformerConfig,
    zipformer2_ctc: SingleModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SingleModelConfig,
    t_one_ctc: SingleModelConfig,
}

#[repr(C)]
struct KeywordSpotterConfig {
    feat_config: FeatureConfig,
    model_config: OnlineModelConfig,
    max_active_paths: i32,
    num_trailing_blanks: i32,
    keywords_score: f32,
    keywords_threshold: f32,
    keywords_file: *const c_char,
    keywords_buf: *const c_char,
    keywords_buf_size: i32,
}

#[repr(C)]
struct KeywordResult {
    keyword: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    count: i32,
    timestamps: *const f32,
    start_time: f32,
    json: *const c_char,
}

#[repr(C)]
struct SpeakerEmbeddingConfig {
    model: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
}

enum Opaque {}

struct Api {
    _library: libloading::Library,
    create_kws: unsafe extern "C" fn(*const KeywordSpotterConfig) -> *const Opaque,
    destroy_kws: unsafe extern "C" fn(*const Opaque),
    create_kws_stream: unsafe extern "C" fn(*const Opaque) -> *const Opaque,
    kws_ready: unsafe extern "C" fn(*const Opaque, *const Opaque) -> i32,
    kws_decode: unsafe extern "C" fn(*const Opaque, *const Opaque),
    kws_result: unsafe extern "C" fn(*const Opaque, *const Opaque) -> *const KeywordResult,
    kws_destroy_result: unsafe extern "C" fn(*const KeywordResult),
    kws_reset: unsafe extern "C" fn(*const Opaque, *const Opaque),
    accept_waveform: unsafe extern "C" fn(*const Opaque, i32, *const f32, i32),
    input_finished: unsafe extern "C" fn(*const Opaque),
    destroy_stream: unsafe extern "C" fn(*const Opaque),
    create_speaker: unsafe extern "C" fn(*const SpeakerEmbeddingConfig) -> *const Opaque,
    destroy_speaker: unsafe extern "C" fn(*const Opaque),
    speaker_dim: unsafe extern "C" fn(*const Opaque) -> i32,
    speaker_stream: unsafe extern "C" fn(*const Opaque) -> *const Opaque,
    speaker_ready: unsafe extern "C" fn(*const Opaque, *const Opaque) -> i32,
    speaker_compute: unsafe extern "C" fn(*const Opaque, *const Opaque) -> *const f32,
    speaker_destroy_embedding: unsafe extern "C" fn(*const f32),
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| {
        let path = crate::turn::onnxruntime_library()
            .ok_or_else(|| "sherpa-onnx engine is not installed".to_string())?
            .with_file_name("libsherpa-onnx-c-api.so");
        // SAFETY: the managed engine's C API library has no load-time side
        // effects beyond linking its bundled ONNX Runtime.
        unsafe {
            let library = libloading::Library::new(&path)
                .map_err(|error| format!("load {}: {error}", path.display()))?;
            macro_rules! sym {
                ($name:literal) => {
                    *library
                        .get(concat!($name, "\0").as_bytes())
                        .map_err(|error| format!("{}: {error}", $name))?
                };
            }
            Ok(Api {
                create_kws: sym!("SherpaOnnxCreateKeywordSpotter"),
                destroy_kws: sym!("SherpaOnnxDestroyKeywordSpotter"),
                create_kws_stream: sym!("SherpaOnnxCreateKeywordStream"),
                kws_ready: sym!("SherpaOnnxIsKeywordStreamReady"),
                kws_decode: sym!("SherpaOnnxDecodeKeywordStream"),
                kws_result: sym!("SherpaOnnxGetKeywordResult"),
                kws_destroy_result: sym!("SherpaOnnxDestroyKeywordResult"),
                kws_reset: sym!("SherpaOnnxResetKeywordStream"),
                accept_waveform: sym!("SherpaOnnxOnlineStreamAcceptWaveform"),
                input_finished: sym!("SherpaOnnxOnlineStreamInputFinished"),
                destroy_stream: sym!("SherpaOnnxDestroyOnlineStream"),
                create_speaker: sym!("SherpaOnnxCreateSpeakerEmbeddingExtractor"),
                destroy_speaker: sym!("SherpaOnnxDestroySpeakerEmbeddingExtractor"),
                speaker_dim: sym!("SherpaOnnxSpeakerEmbeddingExtractorDim"),
                speaker_stream: sym!("SherpaOnnxSpeakerEmbeddingExtractorCreateStream"),
                speaker_ready: sym!("SherpaOnnxSpeakerEmbeddingExtractorIsReady"),
                speaker_compute: sym!("SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding"),
                speaker_destroy_embedding: sym!(
                    "SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding"
                ),
                _library: library,
            })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// The C API loads models from paths, so the embedded models are written once
/// to the user's cache.
fn model_file(name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let dir = Path::new(&home).join(".cache/yuos/agent-ui/wake");
    let path = dir.join(name);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
        return Ok(path);
    }
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let partial = dir.join(format!("{name}.{}.partial", std::process::id()));
    std::fs::write(&partial, bytes)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

fn c_path(path: PathBuf) -> Result<CString, String> {
    CString::new(path.into_os_string().into_encoded_bytes()).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// Stage 1: keyword spotting

pub(crate) struct Detector {
    api: &'static Api,
    spotter: *const Opaque,
    stream: *const Opaque,
    ring: VecDeque<f32>,
}

impl Detector {
    pub(crate) fn new(keywords: &str) -> Result<Self, String> {
        let api = api()?;
        let encoder = c_path(model_file("kws-encoder.int8.onnx", KWS_ENCODER)?)?;
        let decoder = c_path(model_file("kws-decoder.onnx", KWS_DECODER)?)?;
        let joiner = c_path(model_file("kws-joiner.int8.onnx", KWS_JOINER)?)?;
        let tokens = c_path(model_file("kws-tokens.txt", KWS_TOKENS.as_bytes())?)?;
        let provider = c"cpu";
        let keywords = CString::new(keywords).map_err(|error| error.to_string())?;
        // SAFETY: every field is a nullable pointer or a number.
        let mut config: KeywordSpotterConfig = unsafe { std::mem::zeroed() };
        config.feat_config = FeatureConfig {
            sample_rate: SAMPLE_RATE as i32,
            feature_dim: 80,
        };
        config.model_config.transducer = TransducerConfig {
            encoder: encoder.as_ptr(),
            decoder: decoder.as_ptr(),
            joiner: joiner.as_ptr(),
        };
        config.model_config.tokens = tokens.as_ptr();
        config.model_config.num_threads = 1;
        config.model_config.provider = provider.as_ptr();
        config.max_active_paths = 4;
        config.num_trailing_blanks = 1;
        config.keywords_score = KWS_SCORE;
        config.keywords_threshold = KWS_THRESHOLD;
        config.keywords_buf = keywords.as_ptr();
        config.keywords_buf_size = keywords.as_bytes().len() as i32;
        // SAFETY: the config and its strings outlive the call.
        let spotter = unsafe { (api.create_kws)(&config) };
        if spotter.is_null() {
            return Err("failed to create the keyword spotter".into());
        }
        // SAFETY: `spotter` is valid.
        let stream = unsafe { (api.create_kws_stream)(spotter) };
        Ok(Self {
            api,
            spotter,
            stream,
            ring: VecDeque::with_capacity(RING_SECS * SAMPLE_RATE),
        })
    }

    /// Feeds audio; returns the wake phrase audio when it is spotted.
    pub(crate) fn push(&mut self, chunk: &[f32]) -> Option<Vec<f32>> {
        self.ring.extend(chunk.iter().copied());
        if self.ring.len() > RING_SECS * SAMPLE_RATE {
            let excess = self.ring.len() - RING_SECS * SAMPLE_RATE;
            self.ring.drain(..excess);
        }
        let mut phrase = None;
        // SAFETY: `spotter` and `stream` are valid for `self`'s lifetime.
        unsafe {
            (self.api.accept_waveform)(
                self.stream,
                SAMPLE_RATE as i32,
                chunk.as_ptr(),
                chunk.len() as i32,
            );
            while (self.api.kws_ready)(self.spotter, self.stream) != 0 {
                (self.api.kws_decode)(self.spotter, self.stream);
                let result = (self.api.kws_result)(self.spotter, self.stream);
                if result.is_null() {
                    continue;
                }
                let r = &*result;
                let triggered = !r.keyword.is_null()
                    && !CStr::from_ptr(r.keyword).to_bytes().is_empty()
                    && r.count > 0;
                if triggered {
                    let times = std::slice::from_raw_parts(r.timestamps, r.count as usize);
                    let span = times[times.len() - 1] - times[0];
                    let len = ((span + LEAD_SECS + TRIGGER_DELAY_SECS) * SAMPLE_RATE as f32)
                        as usize;
                    let start = self.ring.len().saturating_sub(len);
                    phrase = Some(self.ring.range(start..).copied().collect());
                }
                (self.api.kws_destroy_result)(result);
                if triggered {
                    (self.api.kws_reset)(self.spotter, self.stream);
                }
            }
        }
        phrase
    }
}

impl Drop for Detector {
    fn drop(&mut self) {
        // SAFETY: created in `new` and destroyed exactly once.
        unsafe {
            (self.api.destroy_stream)(self.stream);
            (self.api.destroy_kws)(self.spotter);
        }
    }
}

// ---------------------------------------------------------------------------
// Stage 2: speaker verification

pub(crate) struct SpeakerEncoder {
    api: &'static Api,
    extractor: *const Opaque,
    dim: usize,
}

impl SpeakerEncoder {
    pub(crate) fn new() -> Result<Self, String> {
        let api = api()?;
        let model = c_path(model_file("speaker-campplus.onnx", SPEAKER_MODEL)?)?;
        let provider = c"cpu";
        let config = SpeakerEmbeddingConfig {
            model: model.as_ptr(),
            num_threads: 1,
            debug: 0,
            provider: provider.as_ptr(),
        };
        // SAFETY: the config and its strings outlive the call.
        let extractor = unsafe { (api.create_speaker)(&config) };
        if extractor.is_null() {
            return Err("failed to create the speaker embedding extractor".into());
        }
        // SAFETY: `extractor` is valid.
        let dim = unsafe { (api.speaker_dim)(extractor) } as usize;
        Ok(Self {
            api,
            extractor,
            dim,
        })
    }

    /// L2-normalized speaker embedding.
    pub(crate) fn embed(&self, audio: &[f32]) -> Option<Vec<f32>> {
        // SAFETY: `extractor` is valid; the stream and embedding are freed here.
        unsafe {
            let stream = (self.api.speaker_stream)(self.extractor);
            (self.api.accept_waveform)(
                stream,
                SAMPLE_RATE as i32,
                audio.as_ptr(),
                audio.len() as i32,
            );
            (self.api.input_finished)(stream);
            let mut embedding = None;
            if (self.api.speaker_ready)(self.extractor, stream) != 0 {
                let raw = (self.api.speaker_compute)(self.extractor, stream);
                if !raw.is_null() {
                    let values = std::slice::from_raw_parts(raw, self.dim).to_vec();
                    (self.api.speaker_destroy_embedding)(raw);
                    let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
                    embedding = (norm > 0.0).then(|| values.iter().map(|v| v / norm).collect());
                }
            }
            (self.api.destroy_stream)(stream);
            embedding
        }
    }
}

impl Drop for SpeakerEncoder {
    fn drop(&mut self) {
        // SAFETY: created in `new` and destroyed exactly once.
        unsafe { (self.api.destroy_speaker)(self.extractor) }
    }
}

/// Mean cosine similarity of a normalized embedding to the enrolled profile.
pub(crate) fn speaker_score(profile: &[Vec<f32>], embedding: &[f32]) -> f32 {
    if profile.is_empty() {
        return 0.0;
    }
    profile
        .iter()
        .map(|enrolled| enrolled.iter().zip(embedding).map(|(a, b)| a * b).sum::<f32>())
        .sum::<f32>()
        / profile.len() as f32
}
