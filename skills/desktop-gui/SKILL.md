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
For web pages inside Helium, prefer the `yuos-browser` App MCP tools (`browser-attached.tabs.list`, `browser-attached.page.snapshot`, `browser-attached.dom.query`, `browser-attached.dom.click`, `browser-attached.dom.fill`, `browser-attached.dom.press`) to read DOM structure and interact directly; fall back to `yu_desktop_vision` only when `yuos-browser` is unavailable or the target is a non-DOM canvas/native dialog.

## Core Workflow
1. **Open / focus**: Call `yu_open_app` with the app name. It focuses the window directly; afterwards omit `window` in `yu_desktop_vision` to operate the active window (or call `list` if switching windows).
2. **Inspect**: Call `observe` **WITHOUT `region`** to capture the entire window in one clickable image (seeing header, sidebar, and bottom input all at once — do NOT slice the window into multiple `region` crops). Try `snapshot` only for native GTK/browser apps.
3. **Interact**:
   - `click` uses zero-based `(x, y)` directly in the latest `observe` image (no need to pass `observation_id`).
   - `type` inputs any Chinese/Unicode/ASCII text directly into the focused field (never shell out to `wl-copy`).
   - `press` sends key chords (`Return`, `ctrl+f`, `ctrl+a`, `Escape`, `Tab`).
4. **Verify before irreversible actions**: Before sending messages, submitting forms, or deleting data, call ONE full-window `observe` (no `region`) to confirm the recipient/target title matches the user's request, then immediately act. Never loop `observe` repeatedly on the same unchanged screen.

## App Cards
- WeChat / 微信: `wechat.md`
