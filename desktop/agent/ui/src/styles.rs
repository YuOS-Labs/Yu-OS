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
    foreground: rgb(0x1f2328),
    card: rgb(0xffffff),
    primary: rgb(0x1f2328),
    primary_foreground: rgb(0xffffff),
    secondary: rgb(0xf6f8fa),
    muted_foreground: rgb(0x656d76),
    accent: rgb(0xf3f4f6),
    destructive: rgb(0xd1242f),
    border: rgb(0xe5e7eb),
    input: rgb(0xd0d7de),
    ring: rgb(0x005cfe),
    sidebar: rgb(0xf6f8fa),
    sidebar_accent: rgb(0xebedf0),
    sidebar_primary: rgb(0x1f2328),
    dark: false,
};

const DARK: Palette = Palette {
    background: rgb(0x0d1117),
    foreground: rgb(0xe6edf3),
    card: rgb(0x161b22),
    primary: rgb(0xe6edf3),
    primary_foreground: rgb(0x0d1117),
    secondary: rgb(0x161b22),
    muted_foreground: rgb(0x8b949e),
    accent: rgb(0x21262d),
    destructive: rgb(0xf85149),
    border: white(0.10),
    input: white(0.16),
    ring: rgb(0x58a6ff),
    sidebar: rgb(0x161b22),
    sidebar_accent: rgb(0x21262d),
    sidebar_primary: rgb(0x1f6feb),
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

pub(crate) fn qr_surface(_theme: &Theme) -> container::Style {
    surface(Some(Color::WHITE), Color::BLACK, bordered(rgb(0xd0d7de), 8.0))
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
    let fill = if p.dark { rgb(0x21262d) } else { rgb(0xf3f4f6) };
    let border = if p.dark { white(0.08) } else { rgb(0xe5e7eb) };
    surface(Some(fill), p.foreground, bordered(border, 16.0))
}

pub(crate) const COMPOSER_RADIUS: f32 = 14.0;

pub(crate) fn composer_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x161b22) } else { rgb(0xffffff) };
    let border = if p.dark { white(0.14) } else { rgb(0xd0d7de) };
    container::Style {
        shadow: Shadow {
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if p.dark { 0.28 } else { 0.06 },
            },
            offset: Vector::new(0.0, 2.0),
            blur_radius: 10.0,
        },
        ..surface(Some(bg), p.foreground, bordered(border, COMPOSER_RADIUS))
    }
}

pub(crate) fn composer_card_dnd(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x161e2e) } else { rgb(0xf5f9ff) };
    container::Style {
        shadow: Shadow {
            color: alpha(p.ring, if p.dark { 0.25 } else { 0.16 }),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 12.0,
        },
        ..surface(
            Some(bg),
            p.foreground,
            Border {
                color: p.ring,
                width: 1.5,
                radius: COMPOSER_RADIUS.into(),
            },
        )
    }
}

pub(crate) fn file_attachment_chip(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x21262d) } else { rgb(0xf3f4f6) };
    let border = if p.dark { white(0.12) } else { rgb(0xd8dee4) };
    surface(Some(bg), p.foreground, bordered(border, 8.0))
}

pub(crate) fn queue_tray(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x161b22) } else { rgb(0xf6f8fa) };
    let border = if p.dark { white(0.10) } else { rgb(0xd8dee4) };
    surface(Some(bg), p.foreground, bordered(border, 12.0))
}

/// Question card docked above the composer: `rounded-xl border-primary/28 shadow-sm`.
pub(crate) fn question_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x161b22) } else { rgb(0xffffff) };
    container::Style {
        shadow: Shadow {
            color: Color { r: 0.0, g: 0.0, b: 0.0, a: if p.dark { 0.24 } else { 0.05 } },
            offset: Vector::new(0.0, 1.0),
            blur_radius: 6.0,
        },
        ..surface(Some(bg), p.foreground, bordered(alpha(p.foreground, 0.28), 14.0))
    }
}

/// Answer tile: `bg-foreground/5`, hover `/8`; picked `bg-accent` with an inner ring.
pub(crate) fn question_option(picked: bool) -> theme::Button {
    let style = move |t: &Theme, hovered: bool| {
        let p = palette(t);
        button::Style {
            shadow_offset: Vector::ZERO,
            background: Some(Background::Color(if picked {
                p.accent
            } else {
                alpha(p.foreground, if hovered { 0.08 } else { 0.05 })
            })),
            overlay: None,
            border_radius: 10.0.into(),
            border_width: if picked { 1.5 } else { 0.0 },
            border_color: alpha(p.foreground, 0.45),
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

/// Numbered option badge; picked becomes a primary check.
pub(crate) fn option_badge(picked: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let p = palette(theme);
        if picked {
            surface(Some(p.primary), p.primary_foreground, bordered(p.primary, 6.0))
        } else {
            let bg = if p.dark { rgb(0x161b22) } else { rgb(0xffffff) };
            surface(Some(bg), p.foreground, bordered(alpha(p.foreground, 0.18), 6.0))
        }
    }
}

pub(crate) fn jump_bottom_pill(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x21262d) } else { rgb(0xffffff) };
    let border = if p.dark { white(0.14) } else { rgb(0xd0d7de) };
    container::Style {
        shadow: Shadow {
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if p.dark { 0.36 } else { 0.10 },
            },
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..surface(Some(bg), p.foreground, bordered(border, 999.0))
    }
}

pub(crate) fn tool_drawer(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x161b22) } else { rgb(0xf6f8fa) };
    let border = if p.dark { white(0.08) } else { rgb(0xe5e7eb) };
    surface(Some(bg), p.foreground, bordered(border, 10.0))
}

pub(crate) fn thumb_card(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark { rgb(0x0d1117) } else { rgb(0xf6f8fa) };
    let border = if p.dark { white(0.14) } else { rgb(0xd8dee4) };
    surface(Some(bg), p.foreground, bordered(border, 10.0))
}

pub(crate) fn thumb_close_btn() -> theme::Button {
    let style = |theme: &Theme, hovered: bool| {
        let p = palette(theme);
        let bg = if p.dark {
            if hovered { rgb(0x30363d) } else { rgb(0x21262d) }
        } else if hovered {
            rgb(0xe5e7eb)
        } else {
            rgb(0xffffff)
        };
        button::Style {
            shadow_offset: Vector::ZERO,
            background: Some(Background::Color(bg)),
            overlay: None,
            border_radius: 999.0.into(),
            border_width: 1.0,
            border_color: if p.dark { white(0.18) } else { rgb(0xd0d7de) },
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

/// Interactive post-reply quick-jump chip: rounded pill with quiet hairline border.
pub(crate) fn action_chip() -> theme::Button {
    let style = |t: &Theme, hovered: bool| {
        let p = palette(t);
        let bg = if hovered {
            p.accent
        } else if p.dark {
            rgb(0x161b22)
        } else {
            rgb(0xf8fafc)
        };
        let border = if hovered {
            if p.dark { white(0.22) } else { rgb(0xb8c2cc) }
        } else if p.dark {
            white(0.11)
        } else {
            rgb(0xd8dee4)
        };
        button::Style {
            shadow_offset: Vector::ZERO,
            background: Some(Background::Color(bg)),
            overlay: None,
            border_radius: 999.0.into(),
            border_width: 1.0,
            border_color: border,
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
    let bg = if p.dark { rgb(0x161b22) } else { rgb(0xf6f8fa) };
    let border = if p.dark { white(0.10) } else { rgb(0xd8dee4) };
    surface(Some(bg), p.foreground, bordered(border, 10.0))
}

pub(crate) fn markdown_style(dark: bool) -> cosmic::widget::markdown::Style {
    let base = if dark {
        cosmic::iced::theme::Palette::DARK
    } else {
        cosmic::iced::theme::Palette::LIGHT
    };
    let mut style = cosmic::widget::markdown::Style::from_palette(base);
    style.inline_code_padding = cosmic::iced::Padding::from([1.5, 5.5]);
    if dark {
        style.inline_code_highlight.background = Background::Color(rgb(0x262c36));
        style.inline_code_highlight.border = Border {
            radius: 5.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        };
        style.inline_code_color = rgb(0xe6edf3);
        style.link_color = rgb(0x58a6ff);
    } else {
        style.inline_code_highlight.background = Background::Color(rgb(0xeff1f3));
        style.inline_code_highlight.border = Border {
            radius: 5.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        };
        style.inline_code_color = rgb(0x1f2328);
        style.link_color = rgb(0x0969da);
    }
    style
}

pub(crate) fn green_dot(_: &Theme) -> container::Style {
    surface(Some(rgb(0x10b981)), rgb(0x10b981), Border { radius: 999.0.into(), ..Border::default() })
}

pub(crate) fn idle_dot(_: &Theme) -> container::Style {
    surface(Some(rgb(0xeab308)), rgb(0xeab308), Border { radius: 999.0.into(), ..Border::default() })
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

/// Skydive-inspired frosted glass top-center capsule pill.
pub(crate) fn skydive_pill(active_ring: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| {
        let p = palette(theme);
        let bg = if p.dark {
            Color { r: 0.095, g: 0.106, b: 0.132, a: 0.93 }
        } else {
            Color { r: 0.935, g: 0.945, b: 0.962, a: 0.93 }
        };
        let border = if active_ring {
            if p.dark {
                Color { r: 0.33, g: 0.78, b: 1.0, a: 0.56 }
            } else {
                Color { r: 0.24, g: 0.58, b: 0.99, a: 0.65 }
            }
        } else if p.dark {
            white(0.16)
        } else {
            Color { r: 1.0, g: 1.0, b: 1.0, a: 0.80 }
        };
        container::Style {
            text_color: Some(p.foreground),
            background: Some(Background::Color(bg)),
            border: Border {
                radius: 999.0.into(),
                width: if active_ring { 1.5 } else { 1.2 },
                color: border,
            },
            shadow: Shadow {
                color: Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: if p.dark { 0.46 } else { 0.15 },
                },
                offset: Vector::new(0.0, 8.0),
                blur_radius: 22.0,
            },
            icon_color: Some(p.foreground),
            snap: true,
        }
    }
}

/// Translucent frosted reply sheet floating cleanly below the Skydive pill.
pub(crate) fn skydive_sheet(theme: &Theme) -> container::Style {
    let p = palette(theme);
    let bg = if p.dark {
        Color { r: 0.082, g: 0.092, b: 0.118, a: 0.94 }
    } else {
        Color { r: 0.965, g: 0.972, b: 0.985, a: 0.95 }
    };
    let border = if p.dark {
        white(0.12)
    } else {
        Color { r: 0.06, g: 0.09, b: 0.16, a: 0.10 }
    };
    container::Style {
        text_color: Some(p.foreground),
        background: Some(Background::Color(bg)),
        border: Border {
            radius: 20.0.into(),
            width: 1.0,
            color: border,
        },
        shadow: Shadow {
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if p.dark { 0.52 } else { 0.15 },
            },
            offset: Vector::new(0.0, 14.0),
            blur_radius: 30.0,
        },
        icon_color: Some(p.foreground),
        snap: true,
    }
}

/// High-contrast circular stop/send button inside the Skydive pill.
pub(crate) fn skydive_action_circle() -> theme::Button {
    let style = |theme: &Theme, hovered: bool| {
        let p = palette(theme);
        let (bg, fg) = if p.dark {
            (
                if hovered { rgb(0xdcdcdc) } else { rgb(0xf5f5f5) },
                rgb(0x171717),
            )
        } else {
            (
                if hovered { rgb(0x2a2a2a) } else { rgb(0x141414) },
                rgb(0xffffff),
            )
        };
        button::Style {
            shadow_offset: Vector::ZERO,
            background: Some(Background::Color(bg)),
            overlay: None,
            border_radius: 999.0.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            outline_width: 0.0,
            outline_color: Color::TRANSPARENT,
            icon_color: Some(fg),
            text_color: Some(fg),
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| style(t, false)),
        disabled: Box::new(move |t| style(t, false)),
        hovered: Box::new(move |_, t| style(t, true)),
        pressed: Box::new(move |_, t| style(t, true)),
    }
}

/// Concentric subtle circular icon button inside the Skydive pill.
pub(crate) fn skydive_pill_icon_btn() -> theme::Button {
    let style = |theme: &Theme, hovered: bool| {
        let p = palette(theme);
        let bg = hovered.then_some(if p.dark {
            white(0.10)
        } else {
            Color { r: 0.0, g: 0.0, b: 0.0, a: 0.06 }
        });
        let fg = if p.dark {
            if hovered { rgb(0xf5f5f5) } else { rgb(0xc6c7c8) }
        } else if hovered {
            rgb(0x141414)
        } else {
            rgb(0x525558)
        };
        button::Style {
            shadow_offset: Vector::ZERO,
            background: bg.map(Background::Color),
            overlay: None,
            border_radius: 999.0.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            outline_width: 0.0,
            outline_color: Color::TRANSPARENT,
            icon_color: Some(fg),
            text_color: Some(fg),
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| style(t, false)),
        disabled: Box::new(move |t| style(t, false)),
        hovered: Box::new(move |_, t| style(t, true)),
        pressed: Box::new(move |_, t| style(t, true)),
    }
}

/// Borderless single-line text input embedded inside the Skydive pill.
pub(crate) fn skydive_input() -> theme::TextInput {
    let appearance = |theme: &Theme| {
        let p = palette(theme);
        let placeholder = if p.dark { rgb(0x9ea3ab) } else { rgb(0x6d6e6e) };
        text_input::Appearance {
            background: Background::Color(Color::TRANSPARENT),
            border_radius: 0.0.into(),
            border_offset: None,
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            label_color: p.foreground,
            placeholder_color: placeholder,
            selected_text_color: p.primary_foreground,
            icon_color: Some(placeholder),
            text_color: Some(p.foreground),
            selected_fill: if p.dark {
                Color::from_rgba8(88, 166, 255, 0.34)
            } else {
                Color::from_rgba8(0, 92, 254, 0.22)
            },
        }
    };
    theme::TextInput::Custom {
        active: Box::new(appearance),
        error: Box::new(appearance),
        hovered: Box::new(appearance),
        focused: Box::new(appearance),
        disabled: Box::new(appearance),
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

pub(crate) fn voice_copied_icon(_theme: &Theme) -> container::Style {
    container::Style {
        icon_color: Some(rgb(0x10b981)),
        text_color: Some(rgb(0x10b981)),
        ..container::Style::default()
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

pub(crate) fn circle_btn(kind: Btn) -> theme::Button {
    let make = move |t: &Theme, hovered: bool, disabled: bool| {
        let mut s = button_style(kind, t, hovered, disabled);
        s.border_radius = 999.0.into();
        s
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| make(t, false, false)),
        disabled: Box::new(move |t| make(t, false, true)),
        hovered: Box::new(move |_, t| make(t, true, false)),
        pressed: Box::new(move |_, t| make(t, true, false)),
    }
}

/// The primary circle with a halo as strong as `glow`, from 0 to 1, while it can be pressed.
pub(crate) fn send_btn(glow: f32) -> theme::Button {
    let make = move |t: &Theme, hovered: bool, disabled: bool| {
        let mut s = button_style(Btn::Primary, t, hovered, disabled);
        s.border_radius = 999.0.into();
        if !disabled {
            let p = palette(t);
            s.outline_width = 1.0 + 3.0 * glow;
            s.outline_color = alpha(p.ring, (0.12 + 0.24 * glow) * if p.dark { 1.3 } else { 1.0 });
        }
        s
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| make(t, false, false)),
        disabled: Box::new(move |t| make(t, false, true)),
        hovered: Box::new(move |_, t| make(t, true, false)),
        pressed: Box::new(move |_, t| make(t, true, false)),
    }
}

pub(crate) fn slider() -> theme::iced::Slider {
    let make = |t: &Theme, hovered: bool, dragging: bool| {
        let p = palette(t);
        let fill = rgb(0x005cfe);
        let track = if p.dark { white(0.16) } else { rgb(0xd8dee4) };
        let thumb_bg = if p.dark { rgb(0xe6edf3) } else { rgb(0xffffff) };
        let thumb_border = if dragging || hovered {
            fill
        } else if p.dark {
            white(0.28)
        } else {
            rgb(0xc8d1da)
        };
        cosmic::iced::widget::slider::Style {
            rail: cosmic::iced::widget::slider::Rail {
                backgrounds: (Background::Color(fill), Background::Color(track)),
                width: 4.0,
                border: Border {
                    radius: 999.0.into(),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
            },
            handle: cosmic::iced::widget::slider::Handle {
                shape: cosmic::iced::widget::slider::HandleShape::Circle {
                    radius: if dragging { 8.0 } else { 7.5 },
                },
                background: Background::Color(thumb_bg),
                border_width: 1.5,
                border_color: thumb_border,
            },
            breakpoint: cosmic::iced::widget::slider::Breakpoint { color: track },
        }
    };
    theme::iced::Slider::Custom {
        active: std::rc::Rc::new(move |t| make(t, false, false)),
        hovered: std::rc::Rc::new(move |t| make(t, true, false)),
        dragging: std::rc::Rc::new(move |t| make(t, true, true)),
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

/// Borderless transparent editor embedded inside `composer_card`.
pub(crate) fn composer_editor(theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let p = palette(theme);
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: p.muted_foreground,
        value: p.foreground,
        selection: if p.dark {
            Color::from_rgba8(88, 166, 255, 0.32)
        } else {
            Color::from_rgba8(0, 92, 254, 0.20)
        },
    }
}
