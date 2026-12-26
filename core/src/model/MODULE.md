# Model Module

## Purpose

`model/` owns local model package/runtime selection and task-specific model
implementations outside the conversational provider layer.

## Responsibilities

- Resolve and validate installed model engine packages.
- Build embedding and other task runtimes.
- Keep architecture/runtime compatibility explicit.
- Expose model tasks to core and CLI callers.

## Key Files

| Path | Role |
| --- | --- |
| `tasks/` | Embedding and task-specific model interfaces/implementations |
| `broker/` | Runtime-agnostic unified local Model Broker (`RuntimeAdapter` trait, memory budget, LRU & pressure eviction, KV prefix cache sizing, priority scheduler, `llama-cpp` & `sherpa-onnx` adapters) |
| `service.rs` | Per-user `yuos-model.service` daemon (`yu model serve`) over `$XDG_RUNTIME_DIR/yuos-model/broker.sock` |
| `ipc.rs` | Unix-socket HTTP client and on-demand launcher for the local Model Broker |
| `engines/` | `llama.cpp` backend |
| `compat.rs` | Host/model compatibility |
| `host_memory.rs` | 64 GB gate for local LLMs (`llama_local`, loopback Ollama), host memory budgets, and per-process CPU + GPU memory accounting |
| `import.rs` | Model import lifecycle |
| `mod.rs` | CLI/task dispatch and exports |
| `local_embedding.rs` | Versioned fixed-model embedding pipe for installed file indexers and Root-produced non-root owner helpers |
| `tasks/llama_embed.rs` | The one resident `WeMM-Embedding-Omni-0.9B` instance (`broker_spec`) and its callers |
| `tasks/decision.rs` | Bounded decision inference over the owner's private System One socket |
| `tasks/llama_stt.rs` | Resident local `Qwen3-ASR-1.7B` speech-to-text over `$XDG_RUNTIME_DIR/yuos-stt/stt.sock` (`yuos-stt.service`) |
| `tasks/stt/azure.rs` | Azure OpenAI deployment audio transport, shared by model CLI and Agent media |
| `tasks/tts.rs` | Offline Chinese/English MeloTTS FP32 kept resident in the Model Broker through the managed sherpa-onnx C API (CLI fallback outside the broker), plus remote speech providers |

## Dependencies

Local LLMs need a 64 GB host (`MemTotal` ≥ 60 GiB). Smaller hosts must use
cloud LLM providers: `yu agent setup text apply` and provider construction
reject local LLMs there, and the setup catalogue marks them
`available: false` with an `unavailable_reason`. Embedding, speech and other
small local models are not gated.

All local model tasks (LLM, STT, Embed, TTS) route through the per-user
unified [Model Broker](../../../docs/model-broker.md) (`yuos-model.service` /
`yu model serve`). The installed embedding model is always resident; the other
models load on demand, so only the models actually invoked are loaded. Cloud
providers bypass the broker entirely. Runtimes plug in through
`broker::adapter::RuntimeAdapter`.

Task callers depend on model-task interfaces, not engine implementation
details. Engine packages are validated before loading; local failure must not
silently fall back to fake embeddings or success-shaped output.

The file-index pipe uses only the installed embedding model slot and managed local
engines, independent of conversational/cloud embed configuration. It carries
no file path, capability, provider credential or executable selector. Root
parentage permits only fixed non-root CPU inference; Workspace file authority
remains at the caller's broker boundary.

The [decision task](../../../docs/decision-model.md) is separately configured
and never sends state to a remote provider. Callers own any effects selected
from its answers and must reauthorize them through their existing tools.

Local embedding uses the installed `llama-cpp` engine (`llama-server
--embeddings --pooling last`) and the `wemm-embedding-omni-0.9b` model of
`catalog.rs`. All callers share one instance with a
2048-token context; longer text is embedded by its beginning.

Catalog downloads and local inference use the active user's shared
`~/.local/share/yuos/{models,engines}` store, independent of an App's
`YUOS_DATA_DIR`. The system catalog also recognizes existing system-managed
models and engines under `/var/lib/yuos`.

Desktop images preinstall `melotts-zh-en` and `sherpa-onnx`, plus
`qwen3-asr-1.7b`, `wemm-embedding-omni-0.9b` and `llama-cpp`, in `/var/lib/yuos`
through the `melotts`, `qwen3-asr` and `wemm-embedding` rootfs features. When the config has no `tts` section
and that model is available, TTS defaults to `local`/`melotts-zh-en`.
Other systems run `yu model download melotts-zh-en`, then
`yu agent setup tts apply --provider local --model melotts-zh-en --speed 1.0`.
`yu model speak '你好，hello' --play` plays a sample through PipeWire.
`--speed` accepts 0.5–2.0 for local speech. The voice shortcut uses this
configuration for streamed voice replies without changing typed chats or
cursor dictation. Local MeloTTS removes common Markdown formatting, expands
common temperature and distance symbols, and asks sherpa-onnx for longer
sentence pauses before synthesis. Voice replies are split into sentences as
text streams in (Pipecat's sentence aggregator), and the next sentence is
synthesized while the current one plays; Escape or the voice HUD pause button stops queued and
current speech. These adjustments improve readability but do not change the
model's underlying voice or pronunciation quality.

The broker runs speech-to-text and local LLMs on the first Vulkan device that
the active `llama-cpp` engine lists, and on the CPU if starting there fails.
Embedding always runs on the CPU and does not load the GPU driver. The published
`wemm-embedding-omni-0.9b` file keeps most weights as BF16, for which `llama.cpp`
has no fast code on ARM. Before the broker loads it, `llama-quantize` of the
engine makes a copy with all of them as Q8_0 in `~/.cache/yuos/embedding-q8`. That
takes two seconds once and gives the same vectors 15 times as fast, in a third
less memory. Without the tool or the space, the published file is used.

The Agent model catalog reports a model as installed when all catalog files
exist either in the system model root or the active owner's default user model
root. Only system-root models are removable through the system catalog UI.
The GUI broker also avoids downloading a duplicate when the active owner
already has every catalog file, and rejects removal unless the system copy is
present.

## Azure OpenAI speech to text

Deploy a Whisper or GPT transcription model in Azure OpenAI and use its
**deployment name**, not the underlying model ID. Use the resource's HTTPS
endpoint from Azure, not the deployment URL or an Azure AI Speech endpoint.

```bash
yu agent setup stt apply --provider azure --model my-transcriber \
  --base-url https://example-resource.openai.azure.com/ \
  --api-key-env AZURE_OPENAI_API_KEY
yu agent setup stt status --json
yu model transcribe audio.wav
```

For private credential storage, replace `--api-key-env AZURE_OPENAI_API_KEY`
with `--api-key-stdin` and supply the key over stdin. Applying again without a
key option keeps the saved key while the endpoint is unchanged; a different
resource needs its own key. `--api-version` is
optional and defaults to `2024-10-21`. Override it if your deployment needs
a different deployment-scoped audio API version. The setup status validates
configuration and key availability without uploading audio or probing Azure.

The Azure provider uses the configured resource and deployment with `api-key`
auth; it does not forward custom headers or follow redirects. Transcription
preserves the input language. `yu model translate` targets the Azure translation
route, which requires a Whisper deployment supporting translation to English.
Use `yu model transcribe` for GPT transcription deployments.

## Tests

```bash
cargo test -p yu model:: -- --test-threads=1
```
