//! Web (shadcn zinc) design tokens mirrored from core/src/agent/web/ui/src/app/globals.css.

use cosmic::iced::{Background, Border, Color, Shadow, Vector};
use cosmic::iced::widget::text_editor;
use cosmic::widget::{button, container, text_input};
use cosmic::{Theme, theme};

pub(crate) const RADIUS: f32 = 10.0;

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8 & 0xff) as u8, (hex & 0xff) as u8)
}

const fn white(alpha: f32) -> Color {
    Color { r: 1.0, g: 1.0, b: 1.0, a: alpha }
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub background: Color,
    pub foreground: Color,
    pub card: Color,
    pub primary: Color,
    pub primary_foreground: Color,
    pub secondary: Color,
    pub muted_foreground: Color,
    pub accent: Color,
    pub destructive: Color,
    pub border: Color,
    pub input: Color,
    pub ring: Color,
    pub sidebar: Color,
    pub sidebar_accent: Color,
    pub sidebar_primary: Color,
    pub dark: bool,
}

const LIGHT: Palette = Palette {
    background: rgb(0xffffff),
    foreground: rgb(0x09090b),
    card: rgb(0xffffff),
    primary: rgb(0x18181b),
    primary_foreground: rgb(0xfafafa),
    secondary: rgb(0xf4f4f5),
    muted_foreground: rgb(0x71717a),
    accent: rgb(0xf4f4f5),
    destructive: rgb(0xe7000b),
    border: rgb(0xe4e4e7),
    input: rgb(0xe4e4e7),
    ring: rgb(0xa1a1aa),
    sidebar: rgb(0xfafafa),
    sidebar_accent: rgb(0xf4f4f5),
    sidebar_primary: rgb(0x18181b),
    dark: false,
};

const DARK: Palette = Palette {
    background: rgb(0x09090b),
    foreground: rgb(0xfafafa),
    card: rgb(0x18181b),
    primary: rgb(0xe4e4e7),
    primary_foreground: rgb(0x18181b),
    secondary: rgb(0x27272a),
    muted_foreground: rgb(0xa1a1aa),
    accent: rgb(0x27272a),
    destructive: rgb(0xff6467),
    border: white(0.10),
    input: white(0.15),
    ring: rgb(0x71717a),
    sidebar: rgb(0x18181b),
    sidebar_accent: rgb(0x27272a),
    sidebar_primary: rgb(0x1447e6),
    dark: true,
};

pub(crate) fn palette(theme: &Theme) -> Palette {
    if theme.cosmic().is_dark { DARK } else { LIGHT }
}

pub(crate) fn active() -> Palette {
    palette(&theme::active())
}

pub(crate) fn alpha(color: Color, a: f32) -> Color {
    Color { a: color.a * a, ..color }
}

fn surface(fill: Option<Color>, text: Color, border: Border) -> container::Style {
    container::Style {
        text_color: Some(text),
        background: fill.map(Background::Color),
        border,
        shadow: Shadow::default(),
        icon_color: Some(text),
        snap: true,
    }
}

fn bordered(color: Color, radius: f32) -> Border {
    Border { radius: radius.into(), width: 1.0, color }
}

pub(crate) fn page(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.background), p.foreground, Border::default())
}

pub(crate) fn sidebar(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.sidebar), p.foreground, Border::default())
}

pub(crate) fn rule(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.border), p.foreground, Border::default())
}

pub(crate) fn muted_text(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(None, p.muted_foreground, Border::default())
}

/// shadcn `Card`: rounded-xl border bg-card.
pub(crate) fn card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.card), p.foreground, bordered(p.border, RADIUS + 4.0))
}

/// Tool card: `Card` with `border-muted`.
pub(crate) fn tool_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    container::Style {
        shadow: Shadow { color: Color { a: 0.1, ..Color::BLACK }, offset: Vector::new(0.0, 1.0), blur_radius: 3.0 },
        ..surface(Some(p.card), p.foreground, bordered(p.secondary, RADIUS + 4.0))
    }
}

pub(crate) fn tool_error_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.card), p.foreground, bordered(alpha(p.destructive, 0.6), RADIUS + 4.0))
}

/// `rounded-md border border-muted` details block.
pub(crate) fn outline_box(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(None, p.foreground, bordered(p.secondary, RADIUS - 2.0))
}

pub(crate) fn warning_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let yellow = if p.dark { rgb(0xfacc15) } else { rgb(0xca8a04) };
    surface(Some(alpha(rgb(0xeab308), 0.05)), yellow, bordered(alpha(rgb(0xeab308), 0.4), RADIUS + 4.0))
}

pub(crate) fn user_pill(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.primary), p.primary_foreground, Border { radius: 16.0.into(), ..Border::default() })
}

pub(crate) fn active_pill(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.secondary), p.foreground, Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn badge(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.destructive), rgb(0xffffff), Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn secondary_badge(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.secondary), p.foreground, Border { radius: 6.0.into(), ..Border::default() })
}

pub(crate) fn pill(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(None, p.foreground, bordered(p.border, 999.0))
}

/// Selectable list card: `rounded-xl border bg-card hover:bg-accent`, selected `border-primary bg-accent`.
pub(crate) fn select_card(selected: bool) -> theme::Button {
    let style = move |t: &Theme, hovered: bool| {
        let p = palette(t);
        button::Style {
            shadow_offset: Vector::ZERO,
            background: Some(Background::Color(if selected || hovered { p.accent } else { p.card })),
            overlay: None,
            border_radius: (RADIUS + 4.0).into(),
            border_width: 1.0,
            border_color: if selected { p.primary } else { p.border },
            outline_width: 0.0,
            outline_color: Color::TRANSPARENT,
            icon_color: Some(p.foreground),
            text_color: Some(p.foreground),
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| style(t, false)),
        disabled: Box::new(move |t| style(t, false)),
        hovered: Box::new(move |_, t| style(t, true)),
        pressed: Box::new(move |_, t| style(t, true)),
    }
}

pub(crate) fn outline_badge(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(None, p.foreground, bordered(p.border, 6.0))
}

pub(crate) fn avatar(theme: &Theme) -> container::Style {
    surface(Some(palette(theme).sidebar_primary), rgb(0xfafafa), Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn code_block(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.secondary), p.foreground, bordered(p.border, 8.0))
}

pub(crate) fn markdown_style(dark: bool) -> cosmic::widget::markdown::Style {
    let base = if dark {
        cosmic::iced::theme::Palette::DARK
    } else {
        cosmic::iced::theme::Palette::LIGHT
    };
    let mut style = cosmic::widget::markdown::Style::from_palette(base);
    style.inline_code_padding = cosmic::iced::Padding::from([1.0, 5.0]);
    if dark {
        style.inline_code_highlight.background = Background::Color(rgb(0x27272a));
        style.inline_code_highlight.border = bordered(white(0.10), 5.0);
        style.inline_code_color = rgb(0xf4f4f5);
        style.link_color = rgb(0x60a5fa);
    } else {
        style.inline_code_highlight.background = Background::Color(rgb(0xf1f3f5));
        style.inline_code_highlight.border = bordered(rgb(0xe4e4e7), 5.0);
        style.inline_code_color = rgb(0x18181b);
        style.link_color = rgb(0x005cfe);
    }
    style
}

pub(crate) fn green_dot(_: &Theme) -> container::Style {
    surface(Some(rgb(0x10b981)), rgb(0x10b981), Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn idle_dot(_: &Theme) -> container::Style {
    surface(Some(rgb(0xeab308)), rgb(0xeab308), Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn radio_ring(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.background), p.foreground, bordered(p.muted_foreground, 999.0))
}

pub(crate) fn radio_dot(theme: &Theme) -> container::Style {
    let p = palette(theme);
    surface(Some(p.foreground), p.foreground, Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn transparent(_theme: &Theme) -> container::Style {
    container::Style::default()
}

pub(crate) fn voice_hud_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark {
        Color { r: 0.075, g: 0.086, b: 0.114, a: 0.94 }
    } else {
        Color { r: 1.0, g: 1.0, b: 1.0, a: 0.95 }
    };
    let border = if p.dark {
        white(0.11)
    } else {
        Color { r: 0.06, g: 0.09, b: 0.16, a: 0.09 }
    };
    container::Style {
        text_color: Some(p.foreground),
        background: Some(Background::Color(bg)),
        border: Border {
            radius: 18.0.into(),
            width: 1.0,
            color: border,
        },
        shadow: Shadow {
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if p.dark { 0.46 } else { 0.13 },
            },
            offset: Vector::new(0.0, 10.0),
            blur_radius: 26.0,
        },
        icon_color: Some(p.foreground),
        snap: true,
    }
}

pub(crate) fn voice_hud_rule(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let color = if p.dark {
        white(0.08)
    } else {
        Color { r: 0.06, g: 0.09, b: 0.16, a: 0.07 }
    };
    surface(Some(color), p.foreground, Border::default())
}

pub(crate) fn voice_tool_chip(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark {
        Color { r: 0.0, g: 0.36, b: 0.996, a: 0.14 }
    } else {
        Color { r: 0.0, g: 0.36, b: 0.996, a: 0.07 }
    };
    let border = if p.dark {
        Color { r: 0.0, g: 0.36, b: 0.996, a: 0.28 }
    } else {
        Color { r: 0.0, g: 0.36, b: 0.996, a: 0.16 }
    };
    surface(Some(bg), p.foreground, bordered(border, 999.0))
}

pub(crate) fn voice_tool_dot(running: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| {
        let color = if running { rgb(0x005cfe) } else { rgb(0x10b981) };
        surface(Some(color), color, Border { radius: 999.0.into(), ..Border::default() })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Btn {
    /// bg-primary text-primary-foreground
    Primary,
    /// hover:bg-accent
    Ghost,
    /// border bg-background hover:bg-accent
    Outline,
    Secondary,
    Destructive,
    /// Sidebar menu row (hover/active = sidebar-accent).
    Nav { active: bool },
    /// Muted text that brightens on hover (group labels, links).
    Subtle,
}

fn button_style(kind: Btn, theme: &Theme, hovered: bool, disabled: bool) -> button::Style {
    let p = palette(theme);
    let (mut bg, mut fg, mut border) = match kind {
        Btn::Primary => (Some(p.primary), p.primary_foreground, None),
        Btn::Ghost => (hovered.then_some(p.accent), p.foreground, None),
        Btn::Outline => (
            Some(if hovered { p.accent } else if p.dark { alpha(p.input, 0.3) } else { p.background }),
            p.foreground,
            Some(if p.dark { p.input } else { p.border }),
        ),
        Btn::Secondary => (Some(p.secondary), p.foreground, None),
        Btn::Destructive => (Some(if p.dark { alpha(p.destructive, 0.6) } else { p.destructive }), rgb(0xffffff), None),
        Btn::Nav { active } => ((active || hovered).then_some(p.sidebar_accent), p.foreground, None),
        Btn::Subtle => (None, if hovered { p.foreground } else { alpha(p.foreground, 0.7) }, None),
    };
    if hovered && matches!(kind, Btn::Primary | Btn::Secondary | Btn::Destructive) {
        bg = bg.map(|c| alpha(c, 0.9));
    }
    if disabled {
        bg = bg.map(|c| alpha(c, 0.5));
        fg = alpha(fg, 0.5);
        border = border.map(|c| alpha(c, 0.5));
    }
    button::Style {
        shadow_offset: Vector::ZERO,
        background: bg.map(Background::Color),
        overlay: None,
        border_radius: (RADIUS - 2.0).into(),
        border_width: if border.is_some() { 1.0 } else { 0.0 },
        border_color: border.unwrap_or(Color::TRANSPARENT),
        outline_width: 0.0,
        outline_color: Color::TRANSPARENT,
        icon_color: Some(fg),
        text_color: Some(fg),
    }
}

pub(crate) fn btn(kind: Btn) -> theme::Button {
    theme::Button::Custom {
        active: Box::new(move |_, t| button_style(kind, t, false, false)),
        disabled: Box::new(move |t| button_style(kind, t, false, true)),
        hovered: Box::new(move |_, t| button_style(kind, t, true, false)),
        pressed: Box::new(move |_, t| button_style(kind, t, true, false)),
    }
}

fn input_appearance(theme: &Theme, focused: bool) -> text_input::Appearance {
    let p = palette(theme);
    text_input::Appearance {
        background: Background::Color(if p.dark { alpha(p.input, 0.3) } else { Color::TRANSPARENT }),
        border_radius: (RADIUS - 2.0).into(),
        border_offset: None,
        border_width: 1.0,
        border_color: if focused { p.ring } else { p.input },
        label_color: p.foreground,
        placeholder_color: p.muted_foreground,
        selected_text_color: p.primary_foreground,
        icon_color: Some(p.muted_foreground),
        text_color: Some(p.foreground),
        selected_fill: alpha(p.ring, 0.5),
    }
}

pub(crate) fn input() -> theme::TextInput {
    theme::TextInput::Custom {
        active: Box::new(|t| input_appearance(t, false)),
        error: Box::new(|t| input_appearance(t, false)),
        hovered: Box::new(|t| input_appearance(t, false)),
        focused: Box::new(|t| input_appearance(t, true)),
        disabled: Box::new(|t| input_appearance(t, false)),
    }
}

pub(crate) fn editor(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let a = input_appearance(theme, matches!(status, text_editor::Status::Focused { .. }));
    text_editor::Style {
        background: a.background,
        border: bordered(a.border_color, RADIUS - 2.0),
        placeholder: a.placeholder_color,
        value: a.text_color.unwrap_or(Color::BLACK),
        selection: a.selected_fill,
    }
}
