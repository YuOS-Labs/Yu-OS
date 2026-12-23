# yuos-sdk (Python)

Official Python SDK for Yu OS applications:

- `yuos_sdk.ai` — Configured system LLM / TTS / STT / embeddings / image generation
- `yuos_sdk.app` — App entrypoints (`@command`, `@desktop`, `run`) and helpers
- `yuos_sdk.gui` — Desktop GUI context, Ask Yu OS overlay, and system file picker
- `yuos_sdk.i18n` — Translated text in the system language (`localized`, `preferred_languages`)
- `yuos_sdk.mcp` — Manifest-bound MCP service runtime
- `yuos_sdk.app_calls` — Controlled App-to-App calls (`call(app_id, tool, arguments)`) mediated by `yuosd`
- `yuos_sdk.calendar` — Write-only local Calendar events & Todo tasks (`create_event`, `create_task`, `apply_invitation`)
- `yuos_sdk.tools` — Kernel AI tool catalog client
- `yuos_sdk.objects` — Canonical App object references
