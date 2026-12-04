//! Yu Agent speaking mark. While the agent responds, the brand symbol's three
//! bars shrink to 54% and back (periods 0.9 s, 0.7 s and 1.1 s) beside the
//! still blue dot, matching the Web and terminal clients.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use cosmic::iced::widget::canvas::{
    self, Canvas, Event, Frame, Geometry, LineCap, Path, Stroke, gradient,
};
use cosmic::iced::{Color, Length, Point, Rectangle, mouse, window};
use cosmic::{Element, Renderer, Theme};

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Official SVG bars: x1, y1, x2, y2, width, period and lead seconds.
const BARS: [[f32; 7]; 3] = [
    [7.524, 53.369, 30.873, 9.456, 7.049, 0.9, 0.0],
    [23.972, 53.369, 39.048, 25.016, 6.657, 0.7, 0.25],
    [39.636, 53.369, 49.197, 35.389, 6.266, 1.1, 0.5],
];
/// Acoustic emblem angular speeds & phases (matches gallery variant 02).
const VOICE_WAVE: [(f32, f32); 3] = [(4.2, 0.0), (5.4, 1.3), (3.6, 2.5)];
const DOT: Point = Point::new(56.084, 54.152);
const DOT_RADIUS: f32 = 3.916;
const BRAND_BLUE: Color = Color::from_rgb8(0, 92, 254);
const SKY_ACCENT: Color = Color::from_rgb8(56, 189, 248);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const VOICE_FRAME_INTERVAL: Duration = Duration::from_millis(33);

struct Speaking;
struct Symbol;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VoiceOrbPhase {
    Listening,
    Thinking,
    Speaking,
    Idle,
}

struct VoiceEmblem {
    phase: VoiceOrbPhase,
    energy: f32,
}

#[derive(Default)]
struct VoiceEmblemState {
    smoothed_energy: f32,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for Symbol {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        _event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        None
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let unit = (bounds.width / 64.0).min(bounds.height / 64.0);
        let left = (bounds.width - 64.0 * unit) / 2.0;
        let top = (bounds.height - 64.0 * unit) / 2.0;
        let at = |x: f32, y: f32| Point::new(left + x * unit, top + y * unit);
        let ink = Color::from(theme.cosmic().on_bg_color());
        for [x1, y1, x2, y2, width, _, _] in BARS {
            frame.stroke(
                &Path::line(at(x1, y1), at(x2, y2)),
                Stroke::default()
                    .with_color(ink)
                    .with_width(width * unit)
                    .with_line_cap(LineCap::Round),
            );
        }
        frame.fill(
            &Path::circle(at(DOT.x, DOT.y), DOT_RADIUS * unit),
            BRAND_BLUE,
        );
        vec![frame.into_geometry()]
    }
}

impl<Message> canvas::Program<Message, Theme, Renderer> for Speaking {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                Some(canvas::Action::request_redraw_at(*now + FRAME_INTERVAL))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let unit = (bounds.width / 64.0).min(bounds.height / 64.0);
        let left = (bounds.width - 64.0 * unit) / 2.0;
        let top = (bounds.height - 64.0 * unit) / 2.0;
        let at = |x: f32, y: f32| Point::new(left + x * unit, top + y * unit);
        let seconds = EPOCH.elapsed().as_secs_f32();
        let ink = Color::from(theme.cosmic().on_bg_color());
        for [x1, y1, x2, y2, width, period, lead] in BARS {
            let phase = ((seconds + lead) / period).fract();
            let length = 1.0 - 0.23 * (1.0 - (std::f32::consts::TAU * phase).cos());
            frame.stroke(
                &Path::line(
                    at(x1, y1),
                    at(x1 + (x2 - x1) * length, y1 + (y2 - y1) * length),
                ),
                Stroke::default()
                    .with_color(ink)
                    .with_width(width * unit)
                    .with_line_cap(LineCap::Round),
            );
        }
        frame.fill(
            &Path::circle(at(DOT.x, DOT.y), DOT_RADIUS * unit),
            BRAND_BLUE,
        );
        vec![frame.into_geometry()]
    }
}

impl<Message> canvas::Program<Message, Theme, Renderer> for VoiceEmblem {
    type State = VoiceEmblemState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let target = match self.phase {
                    VoiceOrbPhase::Listening => self.energy.clamp(0.0, 1.0).powf(0.65).max(0.08),
                    VoiceOrbPhase::Thinking => 0.22,
                    VoiceOrbPhase::Speaking => 0.30,
                    VoiceOrbPhase::Idle => 0.0,
                };
                state.smoothed_energy += (target - state.smoothed_energy) * 0.24;
                if self.phase == VoiceOrbPhase::Idle && state.smoothed_energy < 0.01 {
                    None
                } else {
                    Some(canvas::Action::request_redraw_at(
                        *now + VOICE_FRAME_INTERVAL,
                    ))
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let is_dark = theme.cosmic().is_dark;
        let t = EPOCH.elapsed().as_secs_f32();
        let e = state.smoothed_energy.clamp(0.0, 1.0);
        let thinking = self.phase == VoiceOrbPhase::Thinking;
        let speaking = self.phase == VoiceOrbPhase::Speaking;
        let listening = self.phase == VoiceOrbPhase::Listening;

        let cx = bounds.width / 2.0;
        let cy = bounds.height / 2.0;
        let scale = (bounds.width.min(bounds.height) / 196.0).max(0.5);
        let orb_r = (54.0 + e * 8.0) * scale;

        // Expanding acoustic ripple rings while listening or speaking.
        if listening || speaking {
            let count: &[f32] = if listening { &[0.0, 0.5] } else { &[0.0] };
            let speed = if listening { 0.85 } else { 0.55 };
            for &phase_offset in count {
                let rip = (t * speed + phase_offset).fract();
                let alpha = (1.0 - rip) * (if listening { 0.34 + e * 0.36 } else { 0.24 });
                frame.stroke(
                    &Path::circle(Point::new(cx, cy), orb_r + rip * (28.0 + e * 22.0) * scale),
                    Stroke::default()
                        .with_color(Color { a: alpha, ..BRAND_BLUE })
                        .with_width(1.5 * scale),
                );
            }
        }

        // Subtle ambient aura behind the emblem orb.
        if self.phase != VoiceOrbPhase::Idle {
            frame.fill(
                &Path::circle(Point::new(cx, cy), orb_r + (10.0 + e * 7.0) * scale),
                Color {
                    a: if is_dark { 0.10 + e * 0.10 } else { 0.055 + e * 0.065 },
                    ..BRAND_BLUE
                },
            );
        }

        // Soft circular drop shadow so the orb floats cleanly with no outer box.
        let shadow_base = if is_dark { 0.18_f32 } else { 0.075_f32 };
        for (dy, expand, factor) in [(7.0_f32, 9.0_f32, 0.35_f32), (5.0, 5.0, 0.65), (3.0, 2.0, 1.0)] {
            frame.fill(
                &Path::circle(Point::new(cx, cy + dy * scale), orb_r + expand * scale),
                Color {
                    a: shadow_base * factor,
                    ..Color::BLACK
                },
            );
        }

        // Emblem orb body with smooth top-to-bottom depth gradient.
        let orb_gradient = if is_dark {
            gradient::Linear::new(Point::new(cx, cy - orb_r), Point::new(cx, cy + orb_r))
                .add_stop(0.0, Color::from_rgb8(0x1e, 0x25, 0x38))
                .add_stop(1.0, Color::from_rgb8(0x11, 0x15, 0x21))
        } else {
            gradient::Linear::new(Point::new(cx, cy - orb_r), Point::new(cx, cy + orb_r))
                .add_stop(0.0, Color::from_rgb8(0xff, 0xff, 0xff))
                .add_stop(1.0, Color::from_rgb8(0xee, 0xf3, 0xfc))
        };
        frame.fill(&Path::circle(Point::new(cx, cy), orb_r), orb_gradient);

        // Crisp orb rim; highlights in brand blue while transcribing/thinking.
        let rim_color = if thinking {
            BRAND_BLUE
        } else if is_dark {
            Color { r: 1.0, g: 1.0, b: 1.0, a: 0.14 }
        } else {
            Color { r: 0.06, g: 0.09, b: 0.16, a: 0.12 }
        };
        frame.stroke(
            &Path::circle(Point::new(cx, cy), orb_r),
            Stroke::default()
                .with_color(rim_color)
                .with_width((if thinking { 2.2 } else { 1.2 }) * scale),
        );

        // Orbiting progress highlight arc while transcribing/waiting for first token.
        if thinking {
            let start = t * 5.2;
            let arc = Path::new(|b| {
                let steps = 28;
                let span = std::f32::consts::PI * 0.72;
                for i in 0..=steps {
                    let a = start + span * (i as f32 / steps as f32);
                    let pt = Point::new(cx + a.cos() * orb_r, cy + a.sin() * orb_r);
                    if i == 0 {
                        b.move_to(pt);
                    } else {
                        b.line_to(pt);
                    }
                }
            });
            frame.stroke(
                &arc,
                Stroke::default()
                    .with_color(SKY_ACCENT)
                    .with_width(2.4 * scale)
                    .with_line_cap(LineCap::Round),
            );
        }

        // Official Yu 3 slanted acoustic bars scaled inside the orb.
        let emblem = 1.05 * scale;
        let ox = cx - 32.0 * emblem;
        let oy = cy - 32.0 * emblem;
        let at = |x: f32, y: f32| Point::new(ox + x * emblem, oy + y * emblem);
        let ink = if is_dark {
            Color::from_rgb8(0xf4, 0xf6, 0xfb)
        } else {
            Color::from_rgb8(0x0f, 0x17, 0x2a)
        };

        for (index, [x1, y1, x2, y2, width, period, lead]) in BARS.iter().copied().enumerate() {
            let (speed, phase) = VOICE_WAVE[index];
            let len = match self.phase {
                VoiceOrbPhase::Listening => {
                    (0.58 + (0.20 + e * 0.55) * (0.5 + 0.5 * (t * speed + phase).sin())).min(1.12)
                }
                VoiceOrbPhase::Thinking => 0.64 + 0.30 * (0.5 + 0.5 * (t * 4.5 + phase).sin()),
                VoiceOrbPhase::Speaking => {
                    let p = ((t + lead) / period).fract();
                    1.0 - 0.24 * (1.0 - (std::f32::consts::TAU * p).cos())
                }
                VoiceOrbPhase::Idle => 1.0,
            };
            frame.stroke(
                &Path::line(
                    at(x1, y1),
                    at(x1 + (x2 - x1) * len, y1 + (y2 - y1) * len),
                ),
                Stroke::default()
                    .with_color(ink)
                    .with_width(width * emblem)
                    .with_line_cap(LineCap::Round),
            );
        }

        // Brand blue accent dot with soft layered halo glow.
        let dot_center = at(DOT.x, DOT.y);
        let dot_r = (DOT_RADIUS + e * 2.0 + if thinking { 1.4 } else { 0.0 }) * emblem;
        if self.phase != VoiceOrbPhase::Idle {
            for (mult, alpha) in [(2.6_f32, 0.14_f32), (1.85, 0.26), (1.35, 0.45)] {
                frame.fill(
                    &Path::circle(dot_center, dot_r * mult),
                    Color { a: alpha * (0.75 + e * 0.45), ..BRAND_BLUE },
                );
            }
        }
        frame.fill(&Path::circle(dot_center, dot_r), BRAND_BLUE);

        vec![frame.into_geometry()]
    }
}

pub(crate) fn symbol<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(Symbol)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

pub(crate) fn speaking<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(Speaking)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct ThinkingDots;

impl<Message> canvas::Program<Message, Theme, Renderer> for ThinkingDots {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                Some(canvas::Action::request_redraw_at(*now + VOICE_FRAME_INTERVAL))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let t = EPOCH.elapsed().as_secs_f32();
        let cy = bounds.height / 2.0;
        for i in 0..3 {
            let phase = (t * 4.4 - i as f32 * 0.65).sin();
            let lift = phase.max(0.0);
            let cx = 6.0 + i as f32 * 12.0;
            let r = 2.4 + lift * 0.9;
            let alpha = 0.32 + lift * 0.68;
            frame.fill(
                &Path::circle(Point::new(cx, cy - lift * 2.5), r),
                Color { a: alpha, ..BRAND_BLUE },
            );
        }
        vec![frame.into_geometry()]
    }
}

struct BrailleSpinner;

impl<Message> canvas::Program<Message, Theme, Renderer> for BrailleSpinner {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                Some(canvas::Action::request_redraw_at(*now + FRAME_INTERVAL))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let t = EPOCH.elapsed().as_secs_f32() * 5.2;
        let is_dark = theme.cosmic().is_dark;
        let base = if is_dark {
            Color::from_rgb8(0xc9, 0xd1, 0xd9)
        } else {
            Color::from_rgb8(0x42, 0x4a, 0x53)
        };
        let dx = bounds.width * 0.28;
        let dy = bounds.height * 0.22;
        let cx = bounds.width / 2.0;
        let cy = bounds.height / 2.0;
        let base_r = (bounds.width.min(bounds.height) * 0.088).max(1.0);

        for row in 0..4 {
            for col in 0..2 {
                let phase = t - (row as f32 * 0.65) - (col as f32 * 0.45);
                let wave = 0.5 + 0.5 * phase.sin();
                let alpha = 0.22 + wave * 0.78;
                let r = base_r * (0.82 + wave * 0.30);
                let x = cx + (col as f32 - 0.5) * dx;
                let y = cy + (row as f32 - 1.5) * dy;
                frame.fill(
                    &Path::circle(Point::new(x, y), r),
                    Color { a: alpha, ..base },
                );
            }
        }
        vec![frame.into_geometry()]
    }
}

pub(crate) fn braille_spinner<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(BrailleSpinner)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

pub(crate) fn thinking_dots<'a, Message: 'a>() -> Element<'a, Message> {
    Canvas::new(ThinkingDots)
        .width(Length::Fixed(38.0))
        .height(Length::Fixed(16.0))
        .into()
}

pub(crate) fn voice_emblem<'a, Message: 'a>(
    phase: VoiceOrbPhase,
    energy: f32,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    Canvas::new(VoiceEmblem { phase, energy })
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .into()
}

/// Cursor dictation mark: a small microphone whose halo follows the input
/// level while recording (`Some(peak)`) and shows a spinning arc while
/// transcribing (`None`).
struct DictationMic {
    energy: Option<f32>,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for DictationMic {
    type State = VoiceEmblemState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let target = self.energy.map_or(0.0, |e| e.clamp(0.0, 1.0).powf(0.6));
                state.smoothed_energy += (target - state.smoothed_energy) * 0.3;
                Some(canvas::Action::request_redraw_at(*now + VOICE_FRAME_INTERVAL))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let t = EPOCH.elapsed().as_secs_f32();
        let e = state.smoothed_energy;
        let s = bounds.width.min(bounds.height) / 120.0;
        let c = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let r = 30.0 * s;

        if self.energy.is_some() {
            for offset in [0.0, 0.5] {
                let rip = (t * 0.9 + offset).fract();
                frame.stroke(
                    &Path::circle(c, r + rip * (8.0 + e * 20.0) * s),
                    Stroke::default()
                        .with_color(Color { a: (1.0 - rip) * (0.25 + e * 0.5), ..BRAND_BLUE })
                        .with_width(1.6 * s),
                );
            }
            frame.fill(
                &Path::circle(c, r + (3.0 + e * 14.0) * s),
                Color { a: 0.18 + e * 0.22, ..BRAND_BLUE },
            );
        }

        frame.fill(&Path::circle(c, r), Color::from_rgba8(0x11, 0x15, 0x21, 0.92));

        if self.energy.is_none() {
            let start = t * 5.2;
            let arc = Path::new(|b| {
                for i in 0..=24 {
                    let a = start + std::f32::consts::PI * 0.7 * (i as f32 / 24.0);
                    let pt = Point::new(c.x + a.cos() * r, c.y + a.sin() * r);
                    if i == 0 { b.move_to(pt) } else { b.line_to(pt) }
                }
            });
            frame.stroke(
                &arc,
                Stroke::default().with_color(SKY_ACCENT).with_width(2.4 * s).with_line_cap(LineCap::Round),
            );
        }

        let ink = Stroke::default().with_color(Color::WHITE).with_line_cap(LineCap::Round);
        let at = |x: f32, y: f32| Point::new(c.x + x * s, c.y + y * s);
        frame.stroke(&Path::line(at(0.0, -9.0), at(0.0, 1.0)), ink.with_width(9.0 * s));
        let cup = Path::new(|b| {
            for i in 0..=20 {
                let a = std::f32::consts::PI * (i as f32 / 20.0);
                let pt = at(-a.cos() * 11.0, -1.0 + a.sin() * 10.0);
                if i == 0 { b.move_to(pt) } else { b.line_to(pt) }
            }
        });
        frame.stroke(&cup, ink.with_width(2.2 * s));
        frame.stroke(&Path::line(at(0.0, 9.0), at(0.0, 14.0)), ink.with_width(2.2 * s));
        frame.stroke(&Path::line(at(-5.0, 14.0), at(5.0, 14.0)), ink.with_width(2.2 * s));

        vec![frame.into_geometry()]
    }
}

pub(crate) fn dictation_mic<'a, Message: 'a>(energy: Option<f32>, size: f32) -> Element<'a, Message> {
    Canvas::new(DictationMic { energy })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}
