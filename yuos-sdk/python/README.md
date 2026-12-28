# yuos-sdk (Python)

Official Python SDK for Yu OS applications:

- `yuos_sdk.ai` — Configured system LLM / TTS / STT / embeddings / image generation
- `yuos_sdk.app` — App entrypoints (`@command`, `@desktop`, `run`) and helpers
- `yuos_sdk.gui` — Desktop GUI context, Ask Yu OS overlay, system file picker, and making sure it's the owner
- `yuos_sdk.i18n` — Translated text in the system language (`localized`, `preferred_languages`)
- `yuos_sdk.mcp` — Manifest-bound MCP service runtime
- `yuos_sdk.app_calls` — Controlled App-to-App calls (`call(app_id, tool, arguments)`) mediated by `yuosd`
- `yuos_sdk.calendar` — Write-only local Calendar events & Todo tasks (`create_event`, `create_task`, `apply_invitation`)
- `yuos_sdk.tools` — Kernel AI tool catalog client
- `yuos_sdk.objects` — Canonical App object references

## Install

Requires Python 3.11 or later. In a virtual environment:

```sh
python3 -m pip install https://github.com/YuOS-Labs/Yu-OS/releases/download/yuos-sdk-v0.1.0.dev2026122601/yuos_sdk-0.1.0.dev2026122601-py3-none-any.whl
```

See the [Quickstart](../quickstart.html#install) to build your first App.
