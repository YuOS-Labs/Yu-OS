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
const VOICE_FRAME_INTERVAL: Duration = Duration::from_millis(16);

struct Speaking;
struct Symbol;

struct VoiceEmblem {
    energy: f32,
    processing: bool,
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
                let target = if self.processing {
                    0.22
                } else {
                    self.energy.clamp(0.0, 1.0).powf(0.65).max(0.08)
                };
                state.smoothed_energy += (target - state.smoothed_energy) * 0.22;
                Some(canvas::Action::request_redraw_at(
                    *now + VOICE_FRAME_INTERVAL,
                ))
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
        let e = state.smoothed_energy.clamp(0.06, 1.0);

        let cx = bounds.width / 2.0;
        let cy = bounds.height / 2.0;
        let scale = (bounds.width.min(bounds.height) / 196.0).max(0.5);
        let orb_r = (54.0 + e * 9.0) * scale;

        // Expanding acoustic ripple rings (two staggered phases).
        for phase_offset in [0.0_f32, 0.5] {
            let rip = (t * 0.85 + phase_offset).fract();
            let alpha = (1.0 - rip) * (0.34 + e * 0.36);
            frame.stroke(
                &Path::circle(Point::new(cx, cy), orb_r + rip * (28.0 + e * 24.0) * scale),
                Stroke::default()
                    .with_color(Color { a: alpha, ..BRAND_BLUE })
                    .with_width(1.5 * scale),
            );
        }

        // Subtle ambient aura behind the emblem orb.
        frame.fill(
            &Path::circle(Point::new(cx, cy), orb_r + (10.0 + e * 8.0) * scale),
            Color {
                a: if is_dark { 0.11 + e * 0.10 } else { 0.06 + e * 0.07 },
                ..BRAND_BLUE
            },
        );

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

        // Crisp orb rim; highlights in brand blue while transcribing/sending.
        let rim_color = if self.processing {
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
                .with_width((if self.processing { 2.2 } else { 1.2 }) * scale),
        );

        // Orbiting progress highlight arc while transcribing/sending.
        if self.processing {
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

        for (index, [x1, y1, x2, y2, width, _, _]) in BARS.iter().copied().enumerate() {
            let (speed, phase) = VOICE_WAVE[index];
            let len = if self.processing {
                0.62 + 0.34 * (0.5 + 0.5 * (t * 4.5 + phase).sin())
            } else {
                (0.58 + (0.20 + e * 0.55) * (0.5 + 0.5 * (t * speed + phase).sin())).min(1.12)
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
        let dot_r = (DOT_RADIUS + e * 2.1 + if self.processing { 1.6 } else { 0.0 }) * emblem;
        for (mult, alpha) in [(2.6_f32, 0.14_f32), (1.85, 0.26), (1.35, 0.45)] {
            frame.fill(
                &Path::circle(dot_center, dot_r * mult),
                Color { a: alpha * (0.75 + e * 0.45), ..BRAND_BLUE },
            );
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

pub(crate) fn voice_emblem<'a, Message: 'a>(
    energy: f32,
    processing: bool,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    Canvas::new(VoiceEmblem { energy, processing })
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .into()
}
