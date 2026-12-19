//! Pixel avatars that can replace the Yu mark. Sprites are shared with the
//! desktop shell's `AgentAvatar.qml`; both render the same frame rules.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use cosmic::iced::widget::canvas::{self, Canvas, Event, Frame, Geometry, Path};
use cosmic::iced::{Color, Length, Point, Rectangle, Size, mouse, window};
use cosmic::{Element, Renderer, Theme};
use serde::Deserialize;


/// What the Agent is doing in a voice conversation; drives the avatar's motion
/// here and, through `as_str`, on the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Listening,
    Thinking,
    Speaking,
}

impl Phase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Listening => "listening",
            Phase::Thinking => "thinking",
            Phase::Speaking => "speaking",
        }
    }
}

/// The avatar beside the Live Voice capsule, and its gap to the capsule.
pub(crate) const LIVE_SIZE: f32 = 48.0;
pub(crate) const LIVE_GAP: f32 = 8.0;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
static SCALE: LazyLock<AtomicU32> =
    LazyLock::new(|| AtomicU32::new(crate::overlay::monitor_scale().to_bits()));

/// Device pixels per logical pixel, so each cell covers whole device pixels.
pub(crate) fn set_scale(scale: f32) {
    SCALE.store(scale.max(1.0).to_bits(), Ordering::Relaxed);
}
const FRAME_INTERVAL: Duration = Duration::from_millis(55);

#[derive(Deserialize)]
struct Catalog {
    outline: String,
    #[serde(rename = "mouthOpen")]
    mouth_open: String,
    avatars: Vec<Sprite>,
}

#[derive(Deserialize)]
struct Sprite {
    id: String,
    category: String,
    rows: Vec<String>,
    palette: HashMap<char, Paint>,
}

#[derive(Deserialize)]
struct Paint {
    color: String,
    motion: Option<String>,
}

type Cell = (i32, i32, Color);

struct Part {
    sideways: bool,
    left: bool,
    alternate: bool,
    idle: Option<(f32, f32, f32)>,
    cells: Vec<Cell>,
}

pub(crate) struct Avatar {
    pub(crate) id: String,
    pub(crate) category: String,
    body: Vec<Cell>,
    eyes: Vec<Cell>,
    mouth: Vec<Cell>,
    mouth_open: Vec<Cell>,
    parts: Vec<Part>,
}

static AVATARS: LazyLock<Vec<Avatar>> = LazyLock::new(|| {
    let catalog: Catalog = serde_json::from_str(include_str!(
        "../../../desktop-shell/native/caelestia/assets/agent-avatars.json"
    ))
    .expect("agent-avatars.json is valid");
    let outline = hex(&catalog.outline);
    let open = hex(&catalog.mouth_open);
    catalog
        .avatars
        .into_iter()
        .map(|sprite| build(sprite, outline, open))
        .collect()
});

fn hex(value: &str) -> Color {
    let v = u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(0);
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn build(sprite: Sprite, outline: Color, open_color: Color) -> Avatar {
    let rows: Vec<Vec<char>> = sprite.rows.iter().map(|r| r.chars().collect()).collect();
    let at = |x: i32, y: i32| -> Option<char> {
        let c = *rows.get(usize::try_from(y).ok()?)?.get(usize::try_from(x).ok()?)?;
        (c != '.').then_some(c)
    };
    let paint = |c: char| sprite.palette.get(&c);
    let group = |x: i32, y: i32| -> Option<(String, bool)> {
        let motion = paint(at(x, y)?)?.motion.clone()?;
        Some((motion, x < 8))
    };
    let near = |x: i32, y: i32| {
        [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
            .into_iter()
            .filter(move |&(a, b)| at(a, b).is_some())
    };

    let mut body = Vec::new();
    let mut body_line = Vec::new();
    let mut eyes = Vec::new();
    let mut mouth = Vec::new();
    let mut mouth_open = Vec::new();
    let mut groups: Vec<((String, bool), Vec<Cell>, Vec<Cell>)> = Vec::new();
    let mut add = |key: &(String, bool), line: bool, cell: Cell| {
        let index = match groups.iter().position(|(k, _, _)| k == key) {
            Some(i) => i,
            None => {
                groups.push((key.clone(), Vec::new(), Vec::new()));
                groups.len() - 1
            }
        };
        if line {
            groups[index].1.push(cell);
        } else {
            groups[index].2.push(cell);
        }
    };

    for y in -1..=16 {
        for x in -1..=16 {
            if let Some(c) = at(x, y) {
                let color = paint(c).map(|p| hex(&p.color)).unwrap_or(Color::BLACK);
                let g = group(x, y);
                match (c, &g) {
                    ('e', _) => eyes.push((x, y, color)),
                    ('m', _) => {
                        mouth.push((x, y, color));
                        mouth_open.push((x, y, open_color));
                        if at(x, y + 1).is_some_and(|below| below != 'm') {
                            mouth_open.push((x, y + 1, open_color));
                        }
                    }
                    (_, Some(key)) => add(key, false, (x, y, color)),
                    (_, None) => body.push((x, y, color)),
                }
                // Body edge hidden under a moving part, revealed when the part moves.
                if g.is_some() && near(x, y).any(|(a, b)| group(a, b).is_none()) {
                    body_line.push((x, y, outline));
                }
            } else {
                let mut seen: Vec<Option<(String, bool)>> = Vec::new();
                for (a, b) in near(x, y) {
                    let g = group(a, b);
                    if !seen.contains(&g) {
                        match &g {
                            Some(key) => add(key, true, (x, y, outline)),
                            None => body_line.push((x, y, outline)),
                        }
                        seen.push(g);
                    }
                }
            }
        }
    }
    body_line.extend(body);

    let parts = groups
        .into_iter()
        .map(|((motion, left), line, fill)| {
            let m = motion.as_str();
            let idle = match m {
                "ear" | "swing" => Some((5.0, 0.92, if left { 0.0 } else { 2.5 })),
                "swivel" => Some((5.0, 0.92, 0.0)),
                "leaf" => Some((3.4, 0.86, if left { 0.0 } else { 1.7 })),
                _ => None,
            };
            Part {
                sideways: matches!(m, "petal" | "wiggle" | "swing" | "swivel"),
                left,
                alternate: m == "tail" || (!left && matches!(m, "ear" | "leaf" | "wiggle" | "swing")),
                idle,
                cells: line.into_iter().chain(fill).collect(),
            }
        })
        .collect();

    Avatar {
        id: sprite.id,
        category: sprite.category,
        body: body_line,
        eyes,
        mouth,
        mouth_open,
        parts,
    }
}

pub(crate) fn all() -> &'static [Avatar] {
    &AVATARS
}

pub(crate) fn find(id: &str) -> Option<&'static Avatar> {
    AVATARS.iter().find(|a| a.id == id)
}

fn frac(v: f32) -> f32 {
    v - v.floor()
}

struct AvatarCanvas {
    avatar: &'static Avatar,
    phase: Phase,
}

impl<Message> canvas::Program<Message, Theme, Renderer> for AvatarCanvas {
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
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let a = self.avatar;
        let t = EPOCH.elapsed().as_secs_f32();
        // Work in device pixels: whole pixels per cell, with the grid (18 cells
        // including the outline ring) centred and snapped to the device grid.
        let s = f32::from_bits(SCALE.load(Ordering::Relaxed));
        let px = (bounds.width.min(bounds.height) * s / 18.0).floor().max(1.0);
        let ox = ((bounds.x + bounds.width / 2.0) * s - px * 9.0).round() + px;
        let oy = ((bounds.y + bounds.height / 2.0) * s - px * 9.0).round() + px;
        let speaking = self.phase == Phase::Speaking;
        let listening = self.phase == Phase::Listening;
        let open = speaking && frac(t / 0.44) >= 0.5;
        let dy = if speaking {
            if open { -0.3 } else { 0.0 }
        } else if frac(t / 1.6) >= 0.5 {
            0.2
        } else {
            0.0
        };

        let mut fill = |x: f32, y: f32, w: f32, h: f32, color: Color| {
            let x0 = ox + (x * px).round();
            let y0 = oy + (y * px).round();
            let x1 = ox + ((x + w) * px).round();
            let y1 = oy + ((y + h) * px).round();
            frame.fill(
                &Path::rectangle(
                    Point::new(x0 / s - bounds.x, y0 / s - bounds.y),
                    Size::new((x1 - x0).max(1.0) / s, (y1 - y0).max(1.0) / s),
                ),
                color,
            );
        };
        let draw = |cells: &[Cell], dx: f32, dy: f32, fill: &mut dyn FnMut(f32, f32, f32, f32, Color)| {
            for &(x, y, color) in cells {
                fill(x as f32 + dx, y as f32 + dy, 1.0, 1.0, color);
            }
        };

        draw(&a.body, 0.0, dy, &mut fill);

        if frac(t / 4.4) >= 0.96 && !a.eyes.is_empty() {
            let top = a.eyes.iter().map(|c| c.1).min().unwrap_or(0) as f32;
            let bottom = a.eyes.iter().map(|c| c.1 + 1).max().unwrap_or(0) as f32;
            let mid = (top + bottom) / 2.0;
            for &(x, y, color) in &a.eyes {
                fill(x as f32, mid - 0.15 + (y as f32 + 0.5 - mid) * 0.15 + dy, 1.0, 0.3, color);
            }
        } else {
            draw(&a.eyes, 0.0, dy, &mut fill);
        }

        draw(if open { &a.mouth_open } else { &a.mouth }, 0.0, dy, &mut fill);

        for part in &a.parts {
            let on = if speaking || listening {
                let cycle = if speaking { 0.44 } else { 0.8 };
                let lead = if part.alternate { cycle / 2.0 } else { 0.0 };
                frac((t + lead) / cycle) >= 0.5
            } else if let Some((period, start, lead)) = part.idle {
                frac((t + lead) / period) >= start
            } else {
                false
            };
            let (px, py) = match (on, part.sideways) {
                (false, _) => (0.0, 0.0),
                (true, true) => (if part.left { -1.0 } else { 1.0 }, 0.0),
                (true, false) => (0.0, -1.0),
            };
            draw(&part.cells, px, py + dy, &mut fill);
        }

        vec![frame.into_geometry()]
    }
}

pub(crate) fn view<'a, Message: 'a>(
    avatar: &'static Avatar,
    phase: Phase,
    size: f32,
) -> Element<'a, Message> {
    Canvas::new(AvatarCanvas { avatar, phase })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}
