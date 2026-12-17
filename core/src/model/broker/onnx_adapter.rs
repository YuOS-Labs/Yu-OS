//! `sherpa-onnx` runtime adapter for local ONNX speech synthesis.
//!
//! Runs on demand without holding memory between calls, while still passing
//! through the broker's unified memory budget and priority scheduler.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;

use super::adapter::{
    AdapterCapabilities, BrokerRequest, BrokerResponse, LoadedHandle, ModelSpec, RuntimeAdapter,
};
use crate::model::host_memory::MIB;
use crate::model::registry::Task;
use crate::model::tasks::tts::{normalize_melo_text, validate_local_speed, SHERPA_BINARY};

pub const ENGINE_NAME: &str = "sherpa-onnx";

struct OnnxInstance {
    bin: PathBuf,
    model_dir: PathBuf,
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
            resident: false,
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
        let bin = crate::engine_pkg::active_binary_path("sherpa-onnx", SHERPA_BINARY)
            .ok_or_else(|| "sherpa-onnx is not installed; run `yu engine update sherpa-onnx`".to_string())?;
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
        Ok(LoadedHandle {
            pid: None,
            inner: Arc::new(OnnxInstance { bin, model_dir }),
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
        let instance = handle
            .inner
            .downcast_ref::<OnnxInstance>()
            .ok_or_else(|| "invalid sherpa-onnx handle".to_string())?;

        let BrokerRequest::Synthesize { text, speed } = request else {
            return Err("sherpa-onnx adapter only supports Synthesize requests".into());
        };

        let text = normalize_melo_text(&text);
        if text.trim().is_empty() {
            return Err("text must not be empty".into());
        }
        validate_local_speed(speed)?;

        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let wav = dir.path().join("speech.wav");
        let mut output_arg = std::ffi::OsString::from("--output-filename=");
        output_arg.push(&wav);

        let mut process = tokio::process::Command::new(&instance.bin);
        process
            .current_dir(&instance.model_dir)
            .args([
                "--vits-model=model.onnx",
                "--vits-lexicon=lexicon.txt",
                "--vits-tokens=tokens.txt",
                "--tts-rule-fsts=date.fst,number.fst,phone.fst,new_heteronym.fst",
                "--num-threads=4",
                "--tts-max-num-sentences=1",
                "--tts-silence-scale=0.6",
            ])
            .arg(format!("--vits-length-scale={}", speed.recip()))
            .arg(output_arg)
            .arg("--")
            .arg(&text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let status = tokio::time::timeout(Duration::from_secs(60), process.status())
            .await
            .map_err(|_| "local TTS timed out".to_string())?
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("sherpa-onnx exited with {status}"));
        }

        let audio = tokio::fs::read(&wav).await.map_err(|e| e.to_string())?;
        Ok(BrokerResponse::Synthesize {
            audio_base64: base64::engine::general_purpose::STANDARD.encode(audio),
            format: "wav".into(),
            model: spec.id.clone(),
        })
    }
}
