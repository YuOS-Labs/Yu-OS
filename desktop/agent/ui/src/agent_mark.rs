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
