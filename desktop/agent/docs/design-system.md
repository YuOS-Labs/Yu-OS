# YuAgent Design System

YuAgent is a native Rust/libcosmic application (`ui/`). It follows the active
COSMIC theme instead of defining its own web palette, so light, dark, accent
and high-contrast choices made in system settings apply automatically.

## Surfaces

- `standalone` — the main window: sidebar navigation, conversation list and
  one content page (chat, Activities, Workspaces, Memory or Nearby).
- `overlay` — a 520 px Wayland layer-shell composer (`Super+A`). Its
  transcript shrinks to content and caps at 300 px.
- `voice` — the voice card docked to the panel's Agent button (`Super+Shift+A`).

## Tokens

Use `cosmic::theme::active().cosmic()` for every size and color:

| Need | Source |
| --- | --- |
| Spacing | `spacing.space_xxs` … `spacing.space_l` |
| Corners | `corner_radii.radius_s` and friends |
| Accent / selection | `accent_color()` / `accent.base` |
| Success, warning, destructive | `success_color()`, `warning_color()`, `destructive_color()` |

Custom container and button styles live in `ui/src/styles.rs` and must read
from the theme. The Yu OS brand mark (`#005CFE` dot) is the only fixed brand
color and appears in the logo assets, not in controls.

## Layout rules

- Pages use a 24 px title, a right-aligned refresh/close group and
  `space_l` page padding.
- Navigation and list rows share one selected style (`Button::Standard`)
  against `Button::MenuItem` for idle rows.
- The primary action in a group uses `Button::Suggested`; destructive or stop
  actions use `Button::Destructive`.
- Secondary details (usage, memory sources) stay collapsed behind a
  disclosure until requested.

## Text

All user-visible strings come from Fluent (`ui/i18n/<lang>/yuos-agent-ui.ftl`)
through `fl!`. Never render `Debug` output of protocol enums; map each variant
to a localized label.

## Accessibility and input

- libcosmic's `a11y` feature exposes the widget tree through AccessKit.
- Icon-only buttons always carry a tooltip naming their action.
- State is never conveyed by color alone (for example the responding dot is
  paired with a text label).
- Standalone shortcuts: `Ctrl+N` new conversation, `Ctrl+F` conversation
  search. Overlay: `Escape` stops active work and closes.