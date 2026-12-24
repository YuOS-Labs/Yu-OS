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
- Keeps the embedding model **always resident** when it is installed: it loads
  when the broker starts and serves every embedding call on the computer. See
  [Resident embedding model](#resident-embedding-model).
- Loads every other model **on demand**. Configurations with 0, 1, or any subset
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

The budget covers on-demand models. The resident embedding model is outside it,
so on a small host it never takes the place of speech recognition.

Eviction is fully event-driven (zero periodic polling):
1. **Admission**: before loading a model, if `used + estimated > budget`, idle
   resident models are unloaded lowest-priority first, then least-recently-used.
2. **Idle timeout**: sleeps until the earliest `spec.idle_timeout_secs`
   deadline across loaded on-demand models (default: 300 s TTS, 300 s STT,
   600 s LLM) and sleeps indefinitely when none is loaded.
3. **Host memory pressure**: registers an unprivileged Linux PSI trigger
   (`some 150000 2000000`) on `/proc/pressure/memory` via `poll(POLLPRI)`; on
   notification, idle models are evicted until `MemAvailable` recovers above
   `(MemTotal / 8)` clamped to `1.5–6 GiB`.

## Resident Embedding Model

`core/src/model/tasks/llama_embed.rs::broker_spec` describes the one embedding
instance. The pre-LLM router, semantic memory, the file index and Apps all use
it, whichever provider `[embed]` selects for semantic memory. Its
`idle_timeout_secs` is 0, which the broker never evicts.

- The model is Tencent's `WeMM-Embedding-Omni-0.9B`. The download includes its
  vision file, `mmproj.gguf`, which is not loaded: no caller sends images yet.
- It has a 2048-token context and holds 1.3 GB. A longer context would let one
  long text occupy the instance for a minute. Longer text is embedded by its
  beginning.
- A batch runs one text at a time, so a router query waits for the current text
  and not for the rest of the batch.

### Replacing the Model

A computer that still has the previous model, `qwen3-embedding-0.6b`, downloads
the current one when the broker starts, retries every 10 minutes until that
succeeds, and then deletes the owner's copy of the previous model. The next
`yuos-core` update deletes the copy that came with the image. Until the download
ends there is no local embedding: chat works without tool pre-routing, and the
file index waits.

Vectors of two models do not compare, so every store replaces its old ones:

| Store | How |
| --- | --- |
| Router cache | Starts empty for the new model |
| File index, system journal index | Cleared and indexed again |
| Agent semantic memory | Recomputed from the stored text after the next message, 16 rows at a time; search covers the rows that are done |

## Protection From Low Memory

- `yuos-model.service` sets `MemorySwapMax=0`, and the embedding weights are read
  into memory instead of being mapped from the file, so the kernel can neither
  swap them out nor drop them.
- `yuos-memory-guard` never stops the broker, the embedding model, or a model
  that is loading or serving a request. The broker marks an on-demand model that
  has nothing to do with `oom_score_adj` 500, and only a marked model may be
  stopped. The next request loads it again.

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
