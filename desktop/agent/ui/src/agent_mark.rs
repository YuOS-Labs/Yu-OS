//! Yu Agent speaking mark. While the agent responds, the brand symbol's three
//! bars shrink to 54% and back (periods 0.9 s, 0.7 s and 1.1 s) beside the
//! still blue dot, matching the Web and terminal clients.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use cosmic::iced::advanced::graphics::geometry::Renderer as GeometryRenderer;
use cosmic::iced::advanced::layout::{self, Layout};
use cosmic::iced::advanced::renderer::Renderer as CoreRenderer;
use cosmic::iced::advanced::widget::{self, Tree, Widget};
use cosmic::iced::advanced::{Clipboard, Shell};
use cosmic::iced::widget::canvas::{
    self, Canvas, Event, Frame, Geometry, LineCap, Path, Stroke,
};
use cosmic::iced::{Color, Length, Point, Rectangle, Size, Vector, mouse, window};
use cosmic::{Element, Renderer, Theme};

use crate::overlay::{MIN_HUD_HEIGHT, ResizeCorner};

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Official SVG bars: x1, y1, x2, y2, width, period and lead seconds.
const BARS: [[f32; 7]; 3] = [
    [7.524, 53.369, 30.873, 9.456, 7.049, 0.9, 0.0],
    [23.972, 53.369, 39.048, 25.016, 6.657, 0.7, 0.25],
    [39.636, 53.369, 49.197, 35.389, 6.266, 1.1, 0.5],
];
const DOT: Point = Point::new(56.084, 54.152);
const DOT_RADIUS: f32 = 3.916;
const BRAND_BLUE: Color = Color::from_rgb8(0, 92, 254);
const SKY_ACCENT: Color = Color::from_rgb8(56, 189, 248);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const VOICE_FRAME_INTERVAL: Duration = Duration::from_millis(33);

struct Speaking;
struct Symbol;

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

/// What the Agent is doing, each with a pattern of its own on the orb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Thinking,
    Searching,
    Reading,
    Locating,
    Opening,
    Looking,
}

/// A small sphere of dots. The light on it says what the Agent is doing, and one pattern turns
/// into the next.
struct Orb {
    activity: Activity,
}

struct OrbState {
    /// How much of each pattern shows, in the order of [`Activity`].
    weights: [f32; 6],
    last: Option<Instant>,
}

impl Default for OrbState {
    fn default() -> Self {
        Self { weights: [0.0; 6], last: None }
    }
}

/// 1 at the middle of a soft band and 0 outside it.
fn band(distance: f32, sharpness: f32) -> f32 {
    (-(distance * sharpness).powi(2)).exp()
}

impl<Message> canvas::Program<Message, Theme, Renderer> for Orb {
    type State = OrbState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        let step = state.last.map_or(1.0, |last| {
            1.0 - (-now.saturating_duration_since(last).as_secs_f32() * 7.0).exp()
        });
        state.last = Some(*now);
        for (index, weight) in state.weights.iter_mut().enumerate() {
            let target = if index == self.activity as usize { 1.0 } else { 0.0 };
            *weight += (target - *weight) * step;
        }
        Some(canvas::Action::request_redraw_at(*now + FRAME_INTERVAL))
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        use std::f32::consts::PI;

        const ROWS: usize = 5;
        const COLUMNS: usize = 8;
        const DOTS: usize = ROWS * COLUMNS;

        let mut frame = Frame::new(renderer, bounds.size());
        let t = EPOCH.elapsed().as_secs_f32();
        let radius = bounds.width.min(bounds.height) * 0.45;
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let (ink, accent) = if theme.cosmic().is_dark {
            (Color::from_rgb8(0xc9, 0xd1, 0xd9), SKY_ACCENT)
        } else {
            (Color::from_rgb8(0x6e, 0x77, 0x81), BRAND_BLUE)
        };
        let [thinking, searching, reading, locating, opening, looking] = state.weights;
        let (turn, tilt) = (t * 0.7, 0.4_f32);

        for index in 0..DOTS {
            // Evenly spread over the sphere, which turns about a leaning axis.
            let height = 1.0 - 2.0 * (index as f32 + 0.5) / DOTS as f32;
            let ring = (1.0 - height * height).sqrt();
            let angle = index as f32 * PI * (3.0 - 5.0_f32.sqrt()) + turn;
            let (x, z) = (ring * angle.sin(), ring * angle.cos());
            let (y, z) = (height * tilt.cos() - z * tilt.sin(), height * tilt.sin() + z * tilt.cos());

            // A screen: the same dots on a flat grid.
            let column = (index % COLUMNS) as f32 / (COLUMNS - 1) as f32 * 2.0 - 1.0;
            let row = (index / COLUMNS) as f32 / (ROWS - 1) as f32 * 2.0 - 1.0;

            // Down and back up the sphere, with a rest at either end.
            let line = ((t * 0.55).fract() * 2.6 - 1.3) * if (t * 0.55) as u32 % 2 == 0 { 1.0 } else { -1.0 };
            let spread = (t * 0.8).fract();
            let light = thinking * (0.5 + 0.5 * (height * 3.4 - t * 3.0).sin()).powi(3)
                + searching * (x.atan2(z) - t * 3.4).cos().max(0.0).powi(5)
                + reading * band(-y - line, 3.4)
                + locating * band(z.clamp(-1.0, 1.0).acos() / PI - spread, 5.5) * (1.0 - spread * 0.7)
                + opening * (1.0 - spread)
                + looking * band(column - ((t * 0.6).fract() * 3.0 - 1.5), 2.4);
            let light = light.clamp(0.0, 1.0);

            let grow = 1.0 - opening * 0.5 * (1.0 - spread).powi(2);
            let px = (x * grow) * (1.0 - looking) + column * 0.92 * looking;
            let py = (-y * grow) * (1.0 - looking) + row * 0.6 * looking;
            let depth = (z + 1.0) / 2.0 * (1.0 - looking) + 0.6 * looking;
            frame.fill(
                &Path::circle(
                    Point::new(center.x + px * radius, center.y + py * radius),
                    radius * (0.05 + 0.045 * depth + 0.055 * light),
                ),
                Color {
                    r: ink.r + (accent.r - ink.r) * light,
                    g: ink.g + (accent.g - ink.g) * light,
                    b: ink.b + (accent.b - ink.b) * light,
                    a: ((0.12 + 0.42 * depth) + light * (0.35 + 0.4 * depth)).min(1.0),
                },
            );
        }
        vec![frame.into_geometry()]
    }
}

pub(crate) fn orb<'a, Message: 'a>(activity: Activity, size: f32) -> Element<'a, Message> {
    Canvas::new(Orb { activity })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// An arc that goes round while something has yet to answer.
struct Waiting;

impl<Message> canvas::Program<Message, Theme, Renderer> for Waiting {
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
        let size = bounds.width.min(bounds.height);
        let width = (size * 0.12).max(1.4);
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let radius = (size - width) / 2.0;
        let start = EPOCH.elapsed().as_secs_f32() * 6.0;
        let ink = if theme.cosmic().is_dark {
            Color::from_rgb8(0x9d, 0xa7, 0xb3)
        } else {
            Color::from_rgb8(0x6e, 0x77, 0x81)
        };
        let arc = Path::new(|b| {
            for i in 0..=24 {
                let angle = start + std::f32::consts::PI * 1.4 * (i as f32 / 24.0);
                let point = Point::new(center.x + angle.cos() * radius, center.y + angle.sin() * radius);
                if i == 0 { b.move_to(point) } else { b.line_to(point) }
            }
        });
        frame.stroke(
            &arc,
            Stroke::default().with_color(ink).with_width(width).with_line_cap(LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}

pub(crate) fn waiting<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(Waiting)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// Light that runs round the edge of a card while the Agent answers. It fades in and out, and
/// asks for no frames while it is dark.
struct Beam {
    on: bool,
    radius: f32,
}

#[derive(Default)]
struct BeamState {
    level: f32,
    last: Option<Instant>,
    /// The user asked for less motion.
    still: bool,
}

/// Settings writes this file for the compositor's animations.
fn reduced_motion() -> bool {
    std::env::var_os("HOME").is_some_and(|home| {
        std::fs::read_to_string(std::path::Path::new(&home).join(".config/hypr/yuos-reduce-motion.lua"))
            .is_ok_and(|text| text.contains("enabled = false"))
    })
}

/// The point `at` along the outline of a rounded rectangle, clockwise from its top left corner.
fn along_edge(size: Size, inset: f32, radius: f32, at: f32) -> Point {
    let (w, h) = (size.width - 2.0 * inset, size.height - 2.0 * inset);
    let r = radius.min(w / 2.0).min(h / 2.0);
    let corner = std::f32::consts::FRAC_PI_2 * r;
    let sides = [w - 2.0 * r, corner, h - 2.0 * r, corner, w - 2.0 * r, corner, h - 2.0 * r, corner];
    let mut rest = at.rem_euclid(1.0) * sides.iter().sum::<f32>();
    let mut side = 0;
    while side < 7 && rest > sides[side] {
        rest -= sides[side];
        side += 1;
    }
    let bend = |cx: f32, cy: f32, from: f32| {
        let angle = from + rest / r.max(0.01);
        Point::new(cx + angle.cos() * r, cy + angle.sin() * r)
    };
    use std::f32::consts::{FRAC_PI_2, PI};
    let point = match side {
        0 => Point::new(r + rest, 0.0),
        1 => bend(w - r, r, -FRAC_PI_2),
        2 => Point::new(w, r + rest),
        3 => bend(w - r, h - r, 0.0),
        4 => Point::new(w - r - rest, h),
        5 => bend(r, h - r, FRAC_PI_2),
        6 => Point::new(0.0, h - r - rest),
        _ => bend(r, r, PI),
    };
    Point::new(point.x + inset, point.y + inset)
}

impl<Message> canvas::Program<Message, Theme, Renderer> for Beam {
    type State = BeamState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        let elapsed = state.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32().min(0.1)
        });
        if self.on && state.last.is_none() {
            state.still = reduced_motion();
        }
        let target = if self.on && !state.still { 1.0 } else { 0.0 };
        state.level += (target - state.level) * (1.0 - (-elapsed * 5.0).exp());
        if target == 0.0 && state.level < 0.01 {
            state.level = 0.0;
            state.last = None;
            return None;
        }
        state.last = Some(*now);
        Some(canvas::Action::request_redraw_at(*now + FRAME_INTERVAL))
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        if state.level <= 0.0 {
            return Vec::new();
        }
        const PIECES: usize = 44;
        const LENGTH: f32 = 0.3;

        let mut frame = Frame::new(renderer, bounds.size());
        let head = EPOCH.elapsed().as_secs_f32() / 3.6;
        let point = |i: usize| {
            along_edge(bounds.size(), 1.0, self.radius, head - LENGTH * i as f32 / PIECES as f32)
        };
        let mix = |from: Color, to: Color, share: f32| Color {
            r: from.r + (to.r - from.r) * share,
            g: from.g + (to.g - from.g) * share,
            b: from.b + (to.b - from.b) * share,
            a: 1.0,
        };
        let violet = Color::from_rgb8(0x7a, 0x54, 0xff);
        for i in 0..PIECES {
            let behind = i as f32 / PIECES as f32;
            let color = if behind < 0.2 {
                mix(SKY_ACCENT, BRAND_BLUE, behind / 0.2)
            } else {
                mix(BRAND_BLUE, violet, (behind - 0.2) / 0.8)
            };
            let light = (1.0 - behind).powi(2) * state.level;
            let piece = Path::line(point(i), point(i + 1));
            for (width, share) in [(5.0, 0.16), (1.8, 0.95)] {
                frame.stroke(
                    &piece,
                    Stroke::default()
                        .with_color(Color { a: light * share, ..color })
                        .with_width(width),
                );
            }
        }
        vec![frame.into_geometry()]
    }
}

/// Lies on top of a card with corners of `radius`; it takes no part in clicks.
pub(crate) fn beam<'a, Message: 'a>(on: bool, radius: f32) -> Element<'a, Message> {
    Canvas::new(Beam { on, radius })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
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

struct SkydiveWave {
    energy: f32,
}

#[derive(Default)]
struct SkydiveWaveState {
    smoothed: f32,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for SkydiveWave {
    type State = SkydiveWaveState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                let target = self.energy.clamp(0.0, 1.0);
                let alpha = if target > state.smoothed { 0.42 } else { 0.18 };
                state.smoothed += (target - state.smoothed) * alpha;
                Some(canvas::Action::request_redraw_at(*now + VOICE_FRAME_INTERVAL))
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
        let t = EPOCH.elapsed().as_secs_f32();
        let e = (state.smoothed * 3.8).clamp(0.0, 1.0);
        let is_dark = theme.cosmic().is_dark;
        let base_ink = if is_dark {
            Color::from_rgb8(0xec, 0xec, 0xec)
        } else {
            Color::from_rgb8(0x24, 0x24, 0x24)
        };
        let accent = if is_dark { SKY_ACCENT } else { BRAND_BLUE };
        let tint = (e * 0.85).clamp(0.0, 0.85);
        let bar_color = Color {
            r: base_ink.r + (accent.r - base_ink.r) * tint,
            g: base_ink.g + (accent.g - base_ink.g) * tint,
            b: base_ink.b + (accent.b - base_ink.b) * tint,
            a: 1.0,
        };

        let bar_w = 2.8_f32;
        let gap = 3.2_f32;
        let total_w = 4.0 * bar_w + 3.0 * gap;
        let start_x = (bounds.width - total_w) * 0.5;
        let cy = bounds.height * 0.5;
        let max_h = (bounds.height - 4.0).max(8.0);
        let weights = [0.64_f32, 1.0, 0.92, 0.58];
        let speeds = [3.6_f32, 4.9, 4.3, 3.3];
        let phases = [0.0_f32, 1.1, 2.3, 3.5];

        for i in 0..4 {
            let ripple = 0.5 + 0.5 * (t * speeds[i] + phases[i]).sin();
            let idle_h = 4.6 + ripple * 3.4 * weights[i];
            let live_h = (idle_h + e * (max_h - idle_h) * (0.45 + 0.55 * ripple) * weights[i])
                .clamp(3.4, max_h);
            let x = start_x + i as f32 * (bar_w + gap);
            let y = cy - live_h * 0.5;
            frame.fill(
                &rounded_rect_path(x, y, bar_w, live_h, bar_w * 0.5),
                bar_color,
            );
        }
        vec![frame.into_geometry()]
    }
}

/// Skydive-style 4-bar rounded acoustic listening waveform.
pub(crate) fn skydive_wave<'a, Message: 'a>(
    energy: f32,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    Canvas::new(SkydiveWave { energy })
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .into()
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    Path::new(|b| {
        b.move_to(Point::new(x + r, y));
        b.line_to(Point::new(x + w - r, y));
        b.quadratic_curve_to(Point::new(x + w, y), Point::new(x + w, y + r));
        b.line_to(Point::new(x + w, y + h - r));
        b.quadratic_curve_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h));
        b.line_to(Point::new(x + r, y + h));
        b.quadratic_curve_to(Point::new(x, y + h), Point::new(x, y + h - r));
        b.line_to(Point::new(x, y + r));
        b.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
        b.close();
    })
}

/// Cursor dictation mark: a small microphone whose halo follows the input
/// level while recording (`Some(peak)`) and shows a spinning arc while
/// transcribing (`None`).
struct DictationMic {
    energy: Option<f32>,
}

#[derive(Default)]
struct DictationMicState {
    smoothed_energy: f32,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for DictationMic {
    type State = DictationMicState;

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

/// Voice-wake enrollment mark: a microphone whose halo follows the voice
/// (`level`), ringed by one segment per enrollment phrase. A captured phrase
/// fills its segment and briefly turns the microphone into a check; an arc
/// goes round while the microphone opens or the last phrases are processed
/// (`level` is `None`).
struct WakeEnrollment {
    level: Option<f32>,
    captured: usize,
    total: usize,
    captured_at: Option<Instant>,
    done: bool,
}

const WAKE_CHECK: Duration = Duration::from_millis(900);
const WAKE_FILL: Duration = Duration::from_millis(400);

fn arc_path(center: Point, radius: f32, from: f32, sweep: f32) -> Path {
    Path::new(|b| {
        for i in 0..=32 {
            let angle = from + sweep * (i as f32 / 32.0);
            let point = Point::new(center.x + angle.cos() * radius, center.y + angle.sin() * radius);
            if i == 0 { b.move_to(point) } else { b.line_to(point) }
        }
    })
}

impl<Message> canvas::Program<Message, Theme, Renderer> for WakeEnrollment {
    type State = DictationMicState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Window(window::Event::RedrawRequested(now)) if !self.done => {
                let target = self.level.map_or(0.0, |e| e.clamp(0.0, 1.0).powf(0.6));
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
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        use std::f32::consts::{FRAC_PI_2, TAU};
        let mut frame = Frame::new(renderer, bounds.size());
        let t = EPOCH.elapsed().as_secs_f32();
        let e = state.smoothed_energy;
        let s = bounds.width.min(bounds.height) / 140.0;
        let c = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let r = 34.0 * s;
        let dark = theme.cosmic().is_dark;
        let accent = if dark { SKY_ACCENT } else { BRAND_BLUE };
        let since_capture = self.captured_at.map(|at| at.elapsed());

        let ring = 63.0 * s;
        let gap = 0.16;
        let segment = TAU / self.total as f32 - gap;
        let track = if dark {
            Color::from_rgba8(0xff, 0xff, 0xff, 0.12)
        } else {
            Color::from_rgba8(0x11, 0x15, 0x21, 0.10)
        };
        let stroke = Stroke::default().with_width(5.0 * s).with_line_cap(LineCap::Round);
        for index in 0..self.total {
            let from = -FRAC_PI_2 + gap / 2.0 + index as f32 * (segment + gap);
            frame.stroke(&arc_path(c, ring, from, segment), stroke.with_color(track));
            if index >= self.captured {
                continue;
            }
            let fill = match since_capture {
                Some(elapsed) if index + 1 == self.captured && elapsed < WAKE_FILL => {
                    let x = elapsed.as_secs_f32() / WAKE_FILL.as_secs_f32();
                    1.0 - (1.0 - x).powi(3)
                }
                _ => 1.0,
            };
            frame.stroke(&arc_path(c, ring, from, segment * fill), stroke.with_color(accent));
        }

        if self.level.is_some() && !self.done {
            for offset in [0.0, 0.5] {
                let rip = (t * 0.9 + offset).fract();
                frame.stroke(
                    &Path::circle(c, r + rip * (6.0 + e * 16.0) * s),
                    Stroke::default()
                        .with_color(Color { a: (1.0 - rip) * (0.25 + e * 0.5), ..BRAND_BLUE })
                        .with_width(1.6 * s),
                );
            }
            frame.fill(
                &Path::circle(c, r + (3.0 + e * 13.0) * s),
                Color { a: 0.18 + e * 0.22, ..BRAND_BLUE },
            );
        }

        let checking = since_capture.is_some_and(|elapsed| elapsed < WAKE_CHECK);
        let disk = if self.done || checking {
            BRAND_BLUE
        } else {
            Color::from_rgba8(0x11, 0x15, 0x21, 0.92)
        };
        frame.fill(&Path::circle(c, r), disk);

        if self.level.is_none() && !self.done {
            frame.stroke(
                &arc_path(c, r, t * 5.2, std::f32::consts::PI * 0.7),
                Stroke::default().with_color(SKY_ACCENT).with_width(2.4 * s).with_line_cap(LineCap::Round),
            );
        }

        let ink = Stroke::default().with_color(Color::WHITE).with_line_cap(LineCap::Round);
        if self.done || checking {
            let pop = since_capture
                .filter(|_| !self.done)
                .map_or(1.0, |elapsed| (elapsed.as_secs_f32() / 0.18).min(1.0));
            let k = s * (0.6 + 0.4 * pop);
            let at = |x: f32, y: f32| Point::new(c.x + x * k, c.y + y * k);
            let check = Path::new(|b| {
                b.move_to(at(-12.0, 1.0));
                b.line_to(at(-3.5, 9.5));
                b.line_to(at(13.0, -8.0));
            });
            frame.stroke(&check, ink.with_width(4.2 * k).with_line_join(canvas::LineJoin::Round));
        } else {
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
        }

        vec![frame.into_geometry()]
    }
}

pub(crate) fn wake_enrollment<'a, Message: 'a>(
    level: Option<f32>,
    captured: usize,
    total: usize,
    captured_at: Option<Instant>,
    done: bool,
    size: f32,
) -> Element<'a, Message> {
    Canvas::new(WakeEnrollment {
        level,
        captured,
        total,
        captured_at,
        done,
    })
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

#[derive(Clone, Copy)]
enum AxisMode {
    FixedStart,
    FixedEnd,
    Centered,
}

fn resolve_anchor_coord(
    pos: f32,
    start_vp: f32,
    target_vp: f32,
    last_a: f32,
    started: bool,
    synced: &mut bool,
    mode: AxisMode,
) -> f32 {
    let calc = |v: f32| match mode {
        AxisMode::FixedStart => pos,
        AxisMode::FixedEnd => v - pos,
        AxisMode::Centered => (pos - v * 0.5) * 2.0,
    };
    if matches!(mode, AxisMode::FixedStart) || !started || (target_vp - start_vp).abs() < 1.0 {
        return calc(start_vp);
    }
    let a_new = calc(target_vp);
    if *synced {
        return a_new;
    }
    // Compare against both the pre-resize and target surface sizes directly so pointer
    // coordinates arriving before iced's next relayout never poison `last_a`.
    let a_old = calc(start_vp);
    if (a_new - last_a).abs() <= (a_old - last_a).abs() {
        *synced = true;
        a_new
    } else {
        a_old
    }
}

#[derive(Clone, Copy)]
struct ResizeDrag {
    start_ax: f32,
    start_ay: f32,
    last_ax: f32,
    last_ay: f32,
    start_vw: f32,
    start_vh: f32,
    target_vw: f32,
    target_vh: f32,
    synced_x: bool,
    synced_y: bool,
    start_w: f32,
    start_h: f32,
    last_w: f32,
    last_h: f32,
    started: bool,
    moved: bool,
}

#[derive(Default)]
struct VoiceResizeState {
    drag: Option<ResizeDrag>,
    hovered: bool,
    last_click: Option<Instant>,
}

struct VoiceResizeGrip<Message> {
    corner: ResizeCorner,
    min_width: f32,
    max_size: (f32, f32),
    target_surface: (f32, f32),
    centered_x: bool,
    on_start: Box<dyn Fn(f32, f32) -> Message>,
    on_update: Box<dyn Fn(f32, f32) -> Message>,
    on_end: Box<dyn Fn(f32, f32, bool) -> Message>,
    on_reset: Box<dyn Fn() -> Message>,
}

impl<Message> VoiceResizeGrip<Message> {
    fn corner_rect(&self, bounds: Rectangle) -> Rectangle {
        let hit = 22.0;
        let x = if self.corner.grow_left() {
            bounds.x
        } else {
            bounds.x + (bounds.width - hit).max(0.0)
        };
        let y = if self.corner.grow_up() {
            bounds.y
        } else {
            bounds.y + (bounds.height - hit).max(0.0)
        };
        Rectangle::new(Point::new(x, y), Size::new(hit, hit))
    }

    fn x_mode(&self) -> AxisMode {
        if self.centered_x {
            AxisMode::Centered
        } else if self.corner.grow_left() {
            AxisMode::FixedEnd
        } else {
            AxisMode::FixedStart
        }
    }

    fn y_mode(&self) -> AxisMode {
        if self.corner.grow_up() {
            AxisMode::FixedEnd
        } else {
            AxisMode::FixedStart
        }
    }

    fn initial_anchor_pos(&self, pos: Point, viewport: &Rectangle) -> (f32, f32) {
        let ax = match self.x_mode() {
            AxisMode::FixedStart => pos.x,
            AxisMode::FixedEnd => viewport.width - pos.x,
            AxisMode::Centered => (pos.x - viewport.width * 0.5) * 2.0,
        };
        let ay = match self.y_mode() {
            AxisMode::FixedStart => pos.y,
            AxisMode::FixedEnd => viewport.height - pos.y,
            AxisMode::Centered => (pos.y - viewport.height * 0.5) * 2.0,
        };
        (ax, ay)
    }

    fn cursor_shape(&self) -> mouse::Interaction {
        match self.corner {
            ResizeCorner::BottomRight | ResizeCorner::TopLeft => {
                mouse::Interaction::ResizingDiagonallyDown
            }
            ResizeCorner::TopRight | ResizeCorner::BottomLeft => {
                mouse::Interaction::ResizingDiagonallyUp
            }
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for VoiceResizeGrip<Message> {
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<VoiceResizeState>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(VoiceResizeState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let hit = self.corner_rect(bounds);
        let state = tree.state.downcast_mut::<VoiceResizeState>();
        let now_hovered = cursor.position_over(hit).is_some();
        if state.hovered != now_hovered {
            state.hovered = now_hovered;
            shell.request_redraw();
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(pos) = cursor.position_over(hit) else {
                    return;
                };
                let now = Instant::now();
                if state
                    .last_click
                    .is_some_and(|prev| now.duration_since(prev) <= Duration::from_millis(360))
                {
                    state.last_click = None;
                    state.drag = None;
                    shell.publish((self.on_reset)());
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
                state.last_click = Some(now);
                let (start_ax, start_ay) = self.initial_anchor_pos(pos, viewport);
                let start_w = bounds.width.clamp(self.min_width, self.max_size.0).round();
                let start_h = bounds.height.clamp(MIN_HUD_HEIGHT, self.max_size.1).round();
                state.drag = Some(ResizeDrag {
                    start_ax,
                    start_ay,
                    last_ax: start_ax,
                    last_ay: start_ay,
                    start_vw: viewport.width,
                    start_vh: viewport.height,
                    target_vw: self.target_surface.0,
                    target_vh: self.target_surface.1,
                    synced_x: false,
                    synced_y: false,
                    start_w,
                    start_h,
                    last_w: start_w,
                    last_h: start_h,
                    started: false,
                    moved: false,
                });
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(drag) = state.drag.as_mut() else {
                    return;
                };
                let pos = *position;
                let ax = resolve_anchor_coord(
                    pos.x,
                    drag.start_vw,
                    drag.target_vw,
                    drag.last_ax,
                    drag.started,
                    &mut drag.synced_x,
                    self.x_mode(),
                );
                let ay = resolve_anchor_coord(
                    pos.y,
                    drag.start_vh,
                    drag.target_vh,
                    drag.last_ay,
                    drag.started,
                    &mut drag.synced_y,
                    self.y_mode(),
                );
                drag.last_ax = ax;
                drag.last_ay = ay;

                let dx = ax - drag.start_ax;
                let dy = ay - drag.start_ay;
                if !drag.started {
                    if dx.abs() < 1.0 && dy.abs() < 1.0 {
                        shell.capture_event();
                        return;
                    }
                    drag.started = true;
                    shell.publish((self.on_start)(drag.start_w, drag.start_h));
                }

                let new_w = (drag.start_w + dx)
                    .clamp(self.min_width, self.max_size.0)
                    .round();
                let new_h = (drag.start_h + dy)
                    .clamp(MIN_HUD_HEIGHT, self.max_size.1)
                    .round();
                if (new_w - drag.last_w).abs() >= 1.0 || (new_h - drag.last_h).abs() >= 1.0 {
                    drag.last_w = new_w;
                    drag.last_h = new_h;
                    drag.moved = true;
                    shell.publish((self.on_update)(new_w, new_h));
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let Some(drag) = state.drag.take() else {
                    return;
                };
                if drag.started {
                    shell.publish((self.on_end)(drag.last_w, drag.last_h, drag.moved));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<VoiceResizeState>();
        if state.drag.is_some() || cursor.position_over(self.corner_rect(layout.bounds())).is_some() {
            self.cursor_shape()
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &cosmic::iced::advanced::renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<VoiceResizeState>();
        let is_dark = theme.cosmic().is_dark;
        let color = if state.drag.is_some() {
            Color { a: 0.90, ..BRAND_BLUE }
        } else if state.hovered {
            if is_dark {
                Color { r: 1.0, g: 1.0, b: 1.0, a: 0.58 }
            } else {
                Color { r: 0.06, g: 0.09, b: 0.16, a: 0.50 }
            }
        } else if is_dark {
            Color { r: 1.0, g: 1.0, b: 1.0, a: 0.24 }
        } else {
            Color { r: 0.06, g: 0.09, b: 0.16, a: 0.22 }
        };

        let left = self.corner.grow_left();
        let top = self.corner.grow_up();
        let ox = if left { 0.0 } else { bounds.width };
        let oy = if top { 0.0 } else { bounds.height };
        let sx = if left { 1.0 } else { -1.0 };
        let sy = if top { 1.0 } else { -1.0 };

        let mut frame = Frame::new(renderer, bounds.size());
        let stroke = Stroke::default()
            .with_color(color)
            .with_width(1.4)
            .with_line_cap(LineCap::Round);
        frame.stroke(
            &Path::line(
                Point::new(ox + sx * 13.0, oy + sy * 8.5),
                Point::new(ox + sx * 8.5, oy + sy * 13.0),
            ),
            stroke,
        );
        frame.stroke(
            &Path::line(
                Point::new(ox + sx * 17.0, oy + sy * 8.5),
                Point::new(ox + sx * 8.5, oy + sy * 17.0),
            ),
            stroke,
        );
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(frame.into_geometry());
        });
    }
}

pub(crate) fn voice_resize_grip<'a, Message: 'static>(
    corner: ResizeCorner,
    min_width: f32,
    max_size: (f32, f32),
    target_surface: (f32, f32),
    centered_x: bool,
    on_start: impl Fn(f32, f32) -> Message + 'static,
    on_update: impl Fn(f32, f32) -> Message + 'static,
    on_end: impl Fn(f32, f32, bool) -> Message + 'static,
    on_reset: impl Fn() -> Message + 'static,
) -> Element<'a, Message> {
    Element::new(VoiceResizeGrip {
        corner,
        min_width,
        max_size,
        target_surface,
        centered_x,
        on_start: Box::new(on_start),
        on_update: Box::new(on_update),
        on_end: Box::new(on_end),
        on_reset: Box::new(on_reset),
    })
}
