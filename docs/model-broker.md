# Local Model Broker

Yu OS runs one OS image across both small-memory and large-memory laptops.
Cloud providers and local models remain independent paths: users may run every
modality in the cloud, every modality locally (when hardware permits), or mix
them freely (for example, cloud LLM with local STT, embedding, and TTS).

The **Local Model Broker** (`yu model serve` / `yuos-model.service`) is the
per-user daemon that manages all local models under a single memory budget,
priority queue, and pluggable runtime layer. Cloud providers bypass it
entirely.

## Scope & Process Boundary

- Runs as a non-root systemd user service over
  `$XDG_RUNTIME_DIR/yuos-model/broker.sock` (mode `0600`), never inside root
  `yuosd`.
- Loads models strictly **on demand**. Configurations with 0, 1, or any subset
  of local models only load the models actually invoked.
- Hardware gate for local LLMs: hosts with `< 60 GiB` reported `MemTotal`
  (i.e. below a 64 GB laptop) reject local LLMs (`llama_local` and loopback
  Ollama) at both setup and runtime and mark them unavailable in first-run
  setup. Small local models (STT, embedding, TTS) are not gated.

## Architecture

```
Callers (Agent, Apps via yuosd/ai, semantic indexer, CLI)
   ├── Cloud configured ──▶ Existing cloud providers (unchanged)
   └── Local configured ──▶ Model Broker (broker.sock)
                               ├── PriorityScheduler (Realtime > Interactive > Background)
                               ├── Memory Ledger (budget, CPU + GPU accounting, LRU & pressure eviction)
                               └── AdapterRegistry (RuntimeAdapter trait)
                                     ├── LlamaCppAdapter  (LLM, STT, Embed; KV prefix cache)
                                     ├── OnnxAdapter      (sherpa-onnx TTS; resident via C API)
                                     └── Future runtimes  (ONNX GenAI, OpenVINO, etc.)
```

## Runtime Abstraction (`RuntimeAdapter`)

Broker scheduling and memory management do not depend on `llama.cpp` or ONNX.
Every engine implements `core/src/model/broker/adapter.rs::RuntimeAdapter`:

- `capabilities()` — declares `kv_prefix_cache` and `resident` support.
- `estimate_bytes(spec, kv_cache_mib)` — upfront admission estimate before load.
- `load` / `unload` / `is_alive` — model lifecycle control.
- `actual_bytes(handle)` — defaults to the process's `Pss` from
  `/proc/<pid>/smaps_rollup` plus unique DRM GPU resident memory
  (`drm-resident-gtt` / `vram` / `memory` from `/proc/<pid>/fdinfo`). NVIDIA
  reports no DRM memory; its unified GPU memory is mapped into the process and
  is part of `Pss`.
- `infer(handle, spec, request)` — task-level execution (`Chat`, `Embed`,
  `Transcribe`, `Synthesize`).

Replacing or adding a runtime only requires implementing `RuntimeAdapter` and
registering it in `AdapterRegistry`.

## GPU

STT and local LLMs run on the first Vulkan device that the active `llama-cpp`
engine lists. If `llama-server` cannot start there, the broker logs the failure
and starts the model on the CPU. Embedding and TTS always run on the CPU.

On Linux, `yu engine` installs the Vulkan build of `llama-cpp` by default. It is
the CPU build plus the Vulkan backend, so it also suits systems without a GPU.

## Memory Budget & Eviction

Unified-memory laptops share RAM between CPU and integrated GPU, so the broker
enforces one combined pool (`core/src/model/host_memory.rs`):

- **64 GB+ hosts (`MemTotal >= 60 GiB`)**: `MemTotal - 16 GiB` for the model
  pool (reserving 16 GiB for OS, desktop, and apps).
- **Smaller hosts**: `(MemTotal / 3)` clamped to `3–8 GiB` for compact local
  models.

Eviction is fully event-driven (zero periodic polling):
1. **Admission**: before loading a model, if `used + estimated > budget`, idle
   resident models are unloaded lowest-priority first, then least-recently-used.
2. **Idle timeout**: sleeps until the earliest `spec.idle_timeout_secs`
   deadline across loaded resident models (default: 300 s TTS, 180 s embed,
   300 s STT, 600 s LLM) and sleeps indefinitely when no model is loaded.
3. **Host memory pressure**: registers an unprivileged Linux PSI trigger
   (`some 150000 2000000`) on `/proc/pressure/memory` via `poll(POLLPRI)`; on
   notification, idle models are evicted until `MemAvailable` recovers above
   `(MemTotal / 8)` clamped to `1.5–6 GiB`.

## KV Cache & Scheduling

- **KV cache**: for runtimes advertising `kv_prefix_cache`, local LLMs receive
  up to 2048 MiB of `--cache-ram` (10% of budget, clamped to `512–2048 MiB`),
  `--kv-unified`, `--cache-reuse 256`, and `cache_prompt: true`. STT and
  embedding disable idle KV caching (`--cache-ram 0 --no-cache-idle-slots`).
- **Priority queue**: `Realtime` (STT, TTS) > `Interactive` (LLM chat,
  single-query semantic routing) > `Background` (bulk semantic file indexing).
  Background tasks wait whenever foreground (`Realtime`/`Interactive`) work is
  active or queued.

## HTTP-over-Unix API & CLI

- `GET /health` — liveness probe.
- `GET /v1/status` — host memory, pool budget, pressure state, registered
  runtimes, queue counts, and loaded models.
- `POST /v1/load`, `POST /v1/unload`, `POST /v1/infer`, `POST /v1/infer/stream`
  — lifecycle, unary inference, and SSE streaming chat endpoints.
- CLI: `yu model serve`, `yu model load <name>@<ver>`, `yu model unload <id>`,
  `yu model status`.
