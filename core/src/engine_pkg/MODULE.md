# Engine Package Module

## Purpose

`engine_pkg/` describes downloadable local model engines, their sources,
versions, platform compatibility, installation, and verification.

## Responsibilities

- Maintain known engine metadata and source resolvers.
- Download/install engines into managed locations.
- Verify checksums/layout and report compatibility explicitly.
- Expose engine package lifecycle to model/runtime callers.

## Key Files

| Path | Role |
| --- | --- |
| `mod.rs` | Registry and package lifecycle |
| `manifest.rs` | Engine package manifest types |
| `sources/` | Source-specific resolution/download logic |

## Dependencies

Model engine loaders consume verified package outputs; they do not duplicate
download/version logic. Unknown platform or validation failure is an error, not
a success-shaped fallback.

`yu engine ensure llama-cpp` installs the validated version declared in `mod.rs`
if none is active, and replaces an unpinned CPU build with the GPU build of the
same release. The Qwen3 image feature and `yuos-update-engine.service` run it for
the system registry. On Linux the default `llama-cpp` build is Vulkan;
`--accelerator` or `YUOS_ENGINE_ACCELERATOR` selects another.
The MeloTTS catalog downloads the verified Linux sherpa-onnx shared build,
which carries its own ONNX Runtime. No system-wide ONNX package is needed.

## Tests

```bash
cargo test -p yu engine_pkg:: -- --test-threads=1
```
