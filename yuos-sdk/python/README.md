# yuos-sdk (Python)

Official Python SDK for Yu OS applications:

- `yuos_sdk.mcp` — Manifest-bound MCP service runtime
- `yuos_sdk.ai` — Configured system LLM / TTS / STT / embeddings / image generation
- `yuos_sdk.gui` — Desktop GUI context, Ask Yu OS overlay, and system file picker
- `yuos_sdk.memory` — Searchable App memory (`remember`, `search`, `list`, `show`, `forget`)
- `yuos_sdk.events` — Idempotent App event publication (`publish`)
- `yuos_sdk.app_calls` — Declared App-to-App MCP calls (`call`)
- `yuos_sdk.credentials` — System credential store access (`load_credential`)
- `yuos_sdk.channels` — Messaging channel bridge (`run`, `status`, `stop`, `configure`)
- `yuos_sdk.snapshot` — Filesystem mutation checkpoints (`snapshot`, `snapshot_pair`)
- `yuos_sdk.atomic` / `yuos_sdk.paths` — Atomic file writes and path canonicalization
