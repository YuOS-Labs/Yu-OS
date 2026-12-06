---
name: desktop-gui
description: "Operate desktop GUI application windows via screenshots, clicking buttons, typing into inputs, and keyboard shortcuts."
triggers:
  - 点击屏幕
  - 点击按钮
  - 操作窗口
  - click window
  - GUI automation
---

# Desktop GUI Automation

Use this workflow only for GUI apps that do not already have a structured App MCP tool.

## Core Workflow
1. **Open / focus**: Call `yu_open_app` with the app name. It focuses the window directly; afterwards omit `window` in `yu_desktop_vision` to operate the active window (or call `list` if switching windows).
2. **Inspect**: Try `snapshot` for native GTK/browser accessibility trees; if unsupported, call `observe` with a `<= 640x640` `region` crop so the screenshot is clickable.
3. **Interact**:
   - `click` uses zero-based `(x, y)` inside the latest `observe` crop (no need to pass `observation_id`; it defaults to the latest unconsumed crop).
   - `type` inputs any Chinese/Unicode/ASCII text directly into the focused field (never shell out to `wl-copy`).
   - `press` sends key chords (`Return`, `ctrl+f`, `ctrl+a`, `Escape`, `Tab`).
4. **Verify before irreversible actions**: Before sending messages, submitting forms, or deleting data, call `observe` to verify the active recipient/target title matches the user's request. Never blindly press `Down`/`Up` + `Return` after a failed click.

## App Cards
- WeChat / 微信: `wechat.md`
