//! Live Voice with a character: the whole screen is its stage. The surface
//! covers the output but takes input only around the character, so the rest
//! of the desktop stays usable. The user drags the character anywhere; its
//! spot is kept as a fraction of the screen.

use cosmic::app::Task;
use cosmic::iced::platform_specific::runtime::wayland::layer_surface::Action as LayerAction;
use cosmic::iced::runtime::{Action, platform_specific, task};
use cosmic::iced::window::Id as SurfaceId;
use cosmic::iced::{Point, Rectangle, Size};

use crate::Message;

/// The character's size on the stage.
pub(crate) const AVATAR_SIZE: f32 = 72.0;
/// Room around the character that still takes input: hover and its close button.
const PAD: f32 = 12.0;
const EDGE: f32 = 8.0;
const DRAG_SLOP: f32 = 3.0;
const DEFAULT_SPOT: (f32, f32) = (0.5, 0.06);

#[derive(Debug, Clone, Copy)]
struct Drag {
    grab: Point,
    start: Point,
    moved: bool,
}

#[derive(Debug)]
pub(crate) struct LiveStage {
    size: Size,
    /// Centre of the character as a fraction of the stage.
    spot: (f32, f32),
    cursor: Point,
    hovered: bool,
    drag: Option<Drag>,
}

impl LiveStage {
    pub(crate) fn new(size: Size) -> Self {
        Self {
            size,
            spot: load_spot(),
            cursor: Point::ORIGIN,
            hovered: false,
            drag: None,
        }
    }

    pub(crate) fn size(&self) -> Size {
        self.size
    }

    pub(crate) fn set_size(&mut self, size: Size) {
        self.size = size;
    }

    /// Where the character is drawn, always fully on the stage.
    pub(crate) fn avatar(&self) -> Rectangle {
        let x = self.spot.0 * self.size.width - AVATAR_SIZE / 2.0;
        let y = self.spot.1 * self.size.height - AVATAR_SIZE / 2.0;
        Rectangle::new(self.clamp(Point::new(x, y)), Size::new(AVATAR_SIZE, AVATAR_SIZE))
    }

    /// The part of the stage that takes input.
    pub(crate) fn zone(&self) -> Rectangle {
        self.avatar().expand(PAD)
    }

    pub(crate) fn hovered(&self) -> bool {
        self.hovered || self.dragging()
    }

    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some_and(|drag| drag.moved)
    }

    pub(crate) fn pointer(&mut self, position: Point) {
        self.cursor = position;
        if let Some(drag) = self.drag.as_mut() {
            let delta = position - drag.grab;
            if !drag.moved && delta.x.abs().max(delta.y.abs()) < DRAG_SLOP {
                return;
            }
            drag.moved = true;
            let start = drag.start;
            let top_left = self.clamp(start + delta);
            let centre = AVATAR_SIZE / 2.0;
            self.spot = (
                (top_left.x + centre) / self.size.width.max(1.0),
                (top_left.y + centre) / self.size.height.max(1.0),
            );
            return;
        }
        self.hovered = self.zone().contains(position);
    }

    pub(crate) fn left(&mut self) {
        if self.drag.is_none() {
            self.hovered = false;
        }
    }

    /// A press on the character; true when it may become a drag.
    pub(crate) fn press(&mut self) -> bool {
        if !self.zone().contains(self.cursor) {
            return false;
        }
        self.drag = Some(Drag {
            grab: self.cursor,
            start: self.avatar().position(),
            moved: false,
        });
        true
    }

    /// Ends a press: `Some(true)` after a drag, `Some(false)` for a click.
    pub(crate) fn release(&mut self) -> Option<bool> {
        let drag = self.drag.take()?;
        self.hovered = self.zone().contains(self.cursor);
        if drag.moved {
            save_spot(self.spot);
        }
        Some(drag.moved)
    }

    fn clamp(&self, top_left: Point) -> Point {
        let max_x = (self.size.width - AVATAR_SIZE - EDGE).max(EDGE);
        let max_y = (self.size.height - AVATAR_SIZE - EDGE).max(EDGE);
        Point::new(top_left.x.clamp(EDGE, max_x), top_left.y.clamp(EDGE, max_y))
    }
}

/// Limits input to `zone`; `None` takes input everywhere (while dragging).
pub(crate) fn input_zone(id: SurfaceId, zone: Option<Rectangle>) -> Task<Message> {
    task::effect(Action::PlatformSpecific(platform_specific::Action::Wayland(
        platform_specific::wayland::Action::LayerSurface(LayerAction::InputZone {
            id,
            zone: zone.map(|zone| vec![zone]),
        }),
    )))
}

fn load_spot() -> (f32, f32) {
    let Some(value) = crate::overlay::read_agent_ui_prefs() else {
        return DEFAULT_SPOT;
    };
    let read = |key: &str| value.get(key).and_then(|v| v.as_f64()).map(|v| (v as f32).clamp(0.0, 1.0));
    match (read("live_avatar_x"), read("live_avatar_y")) {
        (Some(x), Some(y)) => (x, y),
        _ => DEFAULT_SPOT,
    }
}

fn save_spot(spot: (f32, f32)) {
    crate::overlay::update_agent_ui_prefs(|prefs| {
        prefs.insert("live_avatar_x".into(), serde_json::Value::from(spot.0));
        prefs.insert("live_avatar_y".into(), serde_json::Value::from(spot.1));
    });
}
