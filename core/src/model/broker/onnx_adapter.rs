//! `sherpa-onnx` runtime adapter for local ONNX speech synthesis.
//!
//! Loads the model once through the sherpa-onnx C API and keeps it resident,
//! so each sentence pays only for synthesis, not for model start-up.

use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::Engine as _;
use libloading::Library;

use super::adapter::{
    AdapterCapabilities, BrokerRequest, BrokerResponse, LoadedHandle, ModelSpec, RuntimeAdapter,
};
use crate::model::host_memory::MIB;
use crate::model::registry::Task;
use crate::model::tasks::tts::{normalize_melo_text, validate_local_speed};

pub const ENGINE_NAME: &str = "sherpa-onnx";
const C_API_LIBRARY: &str = "sherpa-onnx-c-api";

// Mirrors sherpa-onnx c-api.h (pinned SHERPA_ONNX_VERSION).
type CStr = *const c_char;

#[repr(C)]
#[derive(Default)]
struct VitsConfig {
    model: CStr,
    lexicon: CStr,
    tokens: CStr,
    data_dir: CStr,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: CStr,
}

#[repr(C)]
#[derive(Default)]
struct MatchaConfig([CStr; 5], f32, f32, CStr);

#[repr(C)]
#[derive(Default)]
struct KokoroConfig([CStr; 4], f32, [CStr; 3]);

#[repr(C)]
#[derive(Default)]
struct KittenConfig([CStr; 4], f32, CStr);

#[repr(C)]
#[derive(Default)]
struct ZipvoiceConfig([CStr; 6], [f32; 4]);

#[repr(C)]
#[derive(Default)]
struct PocketConfig([CStr; 7], i32);

#[repr(C)]
#[derive(Default)]
struct SupertonicConfig([CStr; 7]);

#[repr(C)]
#[derive(Default)]
struct ModelConfig {
    vits: VitsConfig,
    num_threads: i32,
    debug: i32,
    provider: CStr,
    matcha: MatchaConfig,
    kokoro: KokoroConfig,
    kitten: KittenConfig,
    zipvoice: ZipvoiceConfig,
    pocket: PocketConfig,
    supertonic: SupertonicConfig,
}

#[repr(C)]
#[derive(Default)]
struct TtsConfig {
    model: ModelConfig,
    rule_fsts: CStr,
    max_num_sentences: i32,
    rule_fars: CStr,
    silence_scale: f32,
}

#[repr(C)]
struct GeneratedAudio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}

type CreateFn = unsafe extern "C" fn(*const TtsConfig) -> *const c_void;
type DestroyFn = unsafe extern "C" fn(*const c_void);
type GenerateFn = unsafe extern "C" fn(*const c_void, CStr, i32, f32) -> *const GeneratedAudio;
type DestroyAudioFn = unsafe extern "C" fn(*const GeneratedAudio);

struct OnnxInstance {
    tts: Mutex<*const c_void>,
    destroy: DestroyFn,
    generate: GenerateFn,
    destroy_audio: DestroyAudioFn,
    _library: Library,
}

// SAFETY: the sherpa handle is only touched while holding `tts`'s mutex.
unsafe impl Send for OnnxInstance {}
unsafe impl Sync for OnnxInstance {}

impl Drop for OnnxInstance {
    fn drop(&mut self) {
        let tts = *self.tts.get_mut().unwrap_or_else(|e| e.into_inner());
        // SAFETY: `tts` came from SherpaOnnxCreateOfflineTts and is destroyed once.
        unsafe { (self.destroy)(tts) };
    }
}

impl OnnxInstance {
    fn load(model_dir: &std::path::Path) -> Result<Self, String> {
        let library_path = crate::engine_pkg::active_library_path(ENGINE_NAME, C_API_LIBRARY)
            .ok_or_else(|| "sherpa-onnx is not installed; run `yu engine update sherpa-onnx`".to_string())?;
        let path = |name: &str| {
            CString::new(model_dir.join(name).to_string_lossy().into_owned())
                .map_err(|e| e.to_string())
        };
        let model = path("model.onnx")?;
        let lexicon = path("lexicon.txt")?;
        let tokens = path("tokens.txt")?;
        let rule_fsts = CString::new(
            ["date.fst", "number.fst", "phone.fst", "new_heteronym.fst"]
                .map(|name| model_dir.join(name).to_string_lossy().into_owned())
                .join(","),
        )
        .map_err(|e| e.to_string())?;
        let provider = CString::new("cpu").map_err(|e| e.to_string())?;
        let mut config = TtsConfig::default();
        config.model.vits.model = model.as_ptr();
        config.model.vits.lexicon = lexicon.as_ptr();
        config.model.vits.tokens = tokens.as_ptr();
        config.model.num_threads = 4;
        config.model.provider = provider.as_ptr();
        config.rule_fsts = rule_fsts.as_ptr();
        config.max_num_sentences = 1;
        config.silence_scale = 0.6;
        // SAFETY: symbols are resolved from the pinned sherpa-onnx C API and
        // the config's strings outlive the create call.
        unsafe {
            let library = Library::new(&library_path)
                .map_err(|e| format!("load {}: {e}", library_path.display()))?;
            let create: CreateFn = *library
                .get(b"SherpaOnnxCreateOfflineTts\0")
                .map_err(|e| e.to_string())?;
            let destroy: DestroyFn = *library
                .get(b"SherpaOnnxDestroyOfflineTts\0")
                .map_err(|e| e.to_string())?;
            let generate: GenerateFn = *library
                .get(b"SherpaOnnxOfflineTtsGenerate\0")
                .map_err(|e| e.to_string())?;
            let destroy_audio: DestroyAudioFn = *library
                .get(b"SherpaOnnxDestroyOfflineTtsGeneratedAudio\0")
                .map_err(|e| e.to_string())?;
            let tts = create(&config);
            if tts.is_null() {
                return Err(format!("sherpa-onnx failed to load {}", model_dir.display()));
            }
            Ok(Self {
                tts: Mutex::new(tts),
                destroy,
                generate,
                destroy_audio,
                _library: library,
            })
        }
    }

    fn synthesize(&self, text: &str, speed: f32) -> Result<Vec<u8>, String> {
        let text = CString::new(text).map_err(|e| e.to_string())?;
        let tts = self.tts.lock().map_err(|_| "sherpa-onnx handle poisoned".to_string())?;
        // SAFETY: `tts` is a live handle guarded by the mutex; the returned
        // audio is copied before being released.
        unsafe {
            let audio = (self.generate)(*tts, text.as_ptr(), 0, speed);
            if audio.is_null() {
                return Err("sherpa-onnx returned no audio".into());
            }
            let samples = std::slice::from_raw_parts((*audio).samples, (*audio).n.max(0) as usize);
            let wav = encode_wav(samples, (*audio).sample_rate as u32);
            (self.destroy_audio)(audio);
            Ok(wav)
        }
    }
}

fn encode_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
}

pub struct OnnxAdapter;

impl OnnxAdapter {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl RuntimeAdapter for OnnxAdapter {
    fn name(&self) -> &'static str {
        ENGINE_NAME
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            kv_prefix_cache: false,
            resident: true,
        }
    }

    fn estimate_bytes(&self, spec: &ModelSpec, _kv_cache_mib: u32) -> u64 {
        let model_file = if spec.model_path.is_dir() {
            spec.model_path.join("model.onnx")
        } else {
            spec.model_path.clone()
        };
        let size = std::fs::metadata(&model_file).map(|m| m.len()).unwrap_or(180 * MIB);
        size + 180 * MIB
    }

    async fn load(&self, spec: &ModelSpec, _kv_cache_mib: u32) -> Result<LoadedHandle, String> {
        if spec.task != Task::Tts {
            return Err(format!("sherpa-onnx adapter only handles TTS, got {:?}", spec.task));
        }
        let model_dir = if spec.model_path.is_dir() {
            spec.model_path.clone()
        } else {
            spec.model_path
                .parent()
                .map(PathBuf::from)
                .ok_or_else(|| format!("invalid ONNX model path: {}", spec.model_path.display()))?
        };
        if !model_dir.join("model.onnx").is_file() {
            return Err(format!(
                "missing model.onnx in {}",
                model_dir.display()
            ));
        }
        let instance = tokio::task::spawn_blocking(move || OnnxInstance::load(&model_dir))
            .await
            .map_err(|e| e.to_string())??;
        Ok(LoadedHandle {
            pid: None,
            inner: Arc::new(instance),
        })
    }

    async fn unload(&self, _handle: &LoadedHandle) -> Result<(), String> {
        Ok(())
    }

    async fn is_alive(&self, _handle: &LoadedHandle) -> bool {
        true
    }

    async fn infer(
        &self,
        handle: &LoadedHandle,
        spec: &ModelSpec,
        request: BrokerRequest,
    ) -> Result<BrokerResponse, String> {
        let BrokerRequest::Synthesize { text, speed } = request else {
            return Err("sherpa-onnx adapter only supports Synthesize requests".into());
        };

        let text = normalize_melo_text(&text);
        if text.trim().is_empty() {
            return Err("text must not be empty".into());
        }
        validate_local_speed(speed)?;

        let instance = handle.inner.clone();
        let audio = tokio::task::spawn_blocking(move || {
            let instance = instance
                .downcast_ref::<OnnxInstance>()
                .ok_or_else(|| "invalid sherpa-onnx handle".to_string())?;
            instance.synthesize(&text, speed)
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok(BrokerResponse::Synthesize {
            audio_base64: base64::engine::general_purpose::STANDARD.encode(audio),
            format: "wav".into(),
            model: spec.id.clone(),
        })
    }
}
