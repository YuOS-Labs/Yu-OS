//! Selectable rich text and Markdown viewer for Yu OS Agent UI.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cosmic::iced::advanced::layout::{self, Layout};
use cosmic::iced::advanced::renderer::{self, Quad};
use cosmic::iced::advanced::text::{self as core_text, Paragraph as _};
use cosmic::iced::advanced::widget::{self, Tree, Widget};
use cosmic::iced::advanced::clipboard;
use cosmic::iced::advanced::{Clipboard, Shell};
use cosmic::iced::keyboard::{self, Key};
use cosmic::iced::mouse;
use cosmic::iced::widget::text::{Alignment, LineHeight, Shaping, Span, Wrapping};
use cosmic::iced::{
    alignment, Background, Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle,
    Size, Vector,
};
use cosmic::widget::{Column, Row, Space, column, container, markdown};
use cosmic::{Renderer, Theme};

use crate::fl;

static NEXT_BLOCK_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug)]
struct DragGesture {
    anchor: Point,
    current: Point,
    dragging: bool,
}

#[derive(Clone, Copy, Debug)]
struct ExplicitRange {
    block_id: u64,
    start: usize,
    end: usize,
}

#[derive(Default)]
struct SelectionInner {
    drag: Option<DragGesture>,
    explicit: Option<ExplicitRange>,
    last_click: Option<(Instant, Point, u8)>,
    last_copied: Option<Instant>,
    entries: BTreeMap<u64, (i32, i32, String)>,
    revision: u64,
}

/// Write text to Wayland clipboard via `wl-copy` so copied content persists
/// even if an overlay layer surface loses focus or closes.
pub(crate) fn spawn_wl_copy(text: String) {
    if text.is_empty() || !std::path::Path::new("/usr/bin/wl-copy").is_file() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("yuos-wl-copy".into())
        .spawn(move || {
            use std::io::Write as _;
            use std::process::{Command, Stdio};
            if let Ok(mut child) = Command::new("/usr/bin/wl-copy")
                .args(["--type", "text/plain;charset=utf-8"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
            }
        });
}

/// Shared cross-block text selection state owned by the chat UI window.
#[derive(Clone, Default)]
pub(crate) struct Selection(Rc<RefCell<SelectionInner>>);

impl Selection {
    pub(crate) fn clear(&self) {
        let mut inner = self.0.borrow_mut();
        if inner.drag.is_some() || inner.explicit.is_some() || !inner.entries.is_empty() {
            inner.drag = None;
            inner.explicit = None;
            inner.entries.clear();
            inner.revision = inner.revision.wrapping_add(1);
        }
    }

    pub(crate) fn has_selection(&self) -> bool {
        let inner = self.0.borrow();
        !inner.entries.is_empty() || inner.drag.is_some_and(|d| d.dragging)
    }

    pub(crate) fn mark_copied(&self) {
        self.0.borrow_mut().last_copied = Some(Instant::now());
    }

    pub(crate) fn recently_copied(&self) -> bool {
        self.0
            .borrow()
            .last_copied
            .is_some_and(|t| t.elapsed() < Duration::from_millis(1800))
    }

    pub(crate) fn end_drag(&self) {
        let mut inner = self.0.borrow_mut();
        if let Some(drag) = inner.drag.as_mut() {
            if drag.dragging {
                drag.dragging = false;
                if drag.anchor.distance(drag.current) < 2.0 && inner.explicit.is_none() {
                    inner.drag = None;
                    inner.entries.clear();
                    inner.revision = inner.revision.wrapping_add(1);
                }
            }
        }
    }

    pub(crate) fn collect_text(&self) -> Option<String> {
        let inner = self.0.borrow();
        if inner.entries.is_empty() {
            return None;
        }
        let mut ordered: Vec<(i32, i32, &str)> = inner
            .entries
            .values()
            .filter(|(_, _, text)| !text.is_empty())
            .map(|(y, x, text)| (*y, *x, text.as_str()))
            .collect();
        if ordered.is_empty() {
            return None;
        }
        ordered.sort_by_key(|&(y, x, _)| (y, x));
        let mut out = String::new();
        for (i, (_, _, slice)) in ordered.into_iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(slice);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Returns click count: 1 = single, 2 = double (word), 3 = triple (block).
    fn begin_click(&self, pos: Point) -> u8 {
        let now = Instant::now();
        let mut inner = self.0.borrow_mut();
        let count = match inner.last_click {
            Some((prev_t, prev_p, prev_n))
                if now.duration_since(prev_t) <= Duration::from_millis(380)
                    && prev_p.distance(pos) <= 6.0 =>
            {
                if prev_n >= 3 { 1 } else { prev_n + 1 }
            }
            _ => 1,
        };
        inner.last_click = Some((now, pos, count));
        inner.entries.clear();
        inner.explicit = None;
        inner.drag = Some(DragGesture {
            anchor: pos,
            current: pos,
            dragging: count == 1,
        });
        inner.revision = inner.revision.wrapping_add(1);
        count
    }

    fn set_explicit(&self, block_id: u64, start: usize, end: usize) {
        let mut inner = self.0.borrow_mut();
        inner.drag = None;
        inner.entries.clear();
        if start < end {
            inner.explicit = Some(ExplicitRange {
                block_id,
                start,
                end,
            });
        } else {
            inner.explicit = None;
        }
        inner.revision = inner.revision.wrapping_add(1);
    }

    fn update_drag(&self, pos: Point) -> bool {
        let mut inner = self.0.borrow_mut();
        if let Some(drag) = inner.drag.as_mut() {
            if drag.dragging && drag.current != pos {
                drag.current = pos;
                inner.revision = inner.revision.wrapping_add(1);
                return true;
            }
        }
        false
    }

    fn sync_entry(&self, block_id: u64, bounds: Rectangle, text: Option<&str>) {
        let mut inner = self.0.borrow_mut();
        match text {
            Some(slice) if !slice.is_empty() => {
                inner.entries.insert(
                    block_id,
                    (bounds.y.round() as i32, bounds.x.round() as i32, slice.to_string()),
                );
            }
            _ => {
                inner.entries.remove(&block_id);
            }
        }
    }
}

struct State<Link, P: core_text::Paragraph> {
    block_id: u64,
    spans: Vec<Span<'static, Link, P::Font>>,
    plain: String,
    span_pressed: Option<usize>,
    press_pos: Option<Point>,
    paragraph: P,
    last_revision: u64,
    cached_range: Option<(usize, usize)>,
}

/// A rich-text block supporting mouse drag selection, double/triple-click selection,
/// cross-block dragging, and clickable links.
pub(crate) struct SelectableRich<'a, Link, Message>
where
    Link: Clone + 'static,
{
    spans: Vec<Span<'a, Link, Font>>,
    size: Option<Pixels>,
    line_height: LineHeight,
    width: Length,
    height: Length,
    font: Option<Font>,
    color: Option<Color>,
    selection: Selection,
    dark: bool,
    hovered_link: Option<usize>,
    on_link_click: Option<Box<dyn Fn(Link) -> Message + 'a>>,
}

impl<'a, Link, Message> SelectableRich<'a, Link, Message>
where
    Link: Clone + 'static,
{
    pub(crate) fn with_spans(
        spans: impl AsRef<[Span<'a, Link, Font>]>,
        selection: Selection,
        dark: bool,
    ) -> Self {
        Self {
            spans: spans.as_ref().to_vec(),
            size: None,
            line_height: LineHeight::default(),
            width: Length::Shrink,
            height: Length::Shrink,
            font: None,
            color: None,
            selection,
            dark,
            hovered_link: None,
            on_link_click: None,
        }
    }

    pub(crate) fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = Some(size.into());
        self
    }

    pub(crate) fn line_height(mut self, line_height: impl Into<LineHeight>) -> Self {
        self.line_height = line_height.into();
        self
    }

    pub(crate) fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    pub(crate) fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub(crate) fn width(mut self, width: Length) -> Self {
        self.width = width;
        self
    }

    pub(crate) fn on_link_click(mut self, f: impl Fn(Link) -> Message + 'a) -> Self {
        self.on_link_click = Some(Box::new(f));
        self
    }
}

impl<'a, Message: 'a> SelectableRich<'a, (), Message> {
    pub(crate) fn plain(text: String, selection: Selection, dark: bool) -> Self {
        Self::with_spans(vec![Span::new(text)], selection, dark)
    }
}

/// Renders plain text (possibly multi-line) with full per-line & cross-line selection.
pub(crate) fn plain_text<'a, Message: 'a>(
    content: &str,
    size: f32,
    font: Option<Font>,
    color: Option<Color>,
    width: Length,
    selection: Selection,
    dark: bool,
) -> Element<'a, Message, Theme, Renderer> {
    if !content.contains('\n') {
        let mut w = SelectableRich::plain(content.to_string(), selection, dark)
            .size(size)
            .line_height(LineHeight::Relative(1.5))
            .width(width);
        if let Some(f) = font {
            w = w.font(f);
        }
        if let Some(c) = color {
            w = w.color(c);
        }
        return Element::new(w);
    }

    let lines = content.split('\n').map(|line| {
        // Keep empty lines visible with a space so vertical rhythm matches the original text.
        let text = if line.is_empty() {
            " ".to_string()
        } else {
            line.to_string()
        };
        let mut w = SelectableRich::plain(text, selection.clone(), dark)
            .size(size)
            .line_height(LineHeight::Relative(1.5))
            .width(width);
        if let Some(f) = font {
            w = w.font(f);
        }
        if let Some(c) = color {
            w = w.color(c);
        }
        Element::new(w)
    });
    column(lines).spacing(0).width(width).into()
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn hit_byte_offset<P: core_text::Paragraph>(
    paragraph: &P,
    plain: &str,
    bounds: Rectangle,
    point: Point,
) -> usize {
    let local_x = (point.x - bounds.x).clamp(0.0, bounds.width);
    let local_y = (point.y - bounds.y).clamp(0.0, (bounds.height - 1.0).max(0.0));
    if let Some(hit) = paragraph.hit_test(Point::new(local_x, local_y)) {
        clamp_char_boundary(plain, hit.cursor())
    } else if local_x <= 1.0 {
        0
    } else {
        plain.len()
    }
}

fn word_bounds(s: &str, byte_idx: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let idx = clamp_char_boundary(s, byte_idx);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '/';
    let mut start = idx;
    while start > 0 {
        let prev = s[..start].chars().next_back().unwrap();
        if !is_word(prev) {
            break;
        }
        start -= prev.len_utf8();
    }
    let mut end = idx;
    while end < s.len() {
        let next = s[end..].chars().next().unwrap();
        if !is_word(next) {
            break;
        }
        end += next.len_utf8();
    }
    if start == end && idx < s.len() {
        let next = s[idx..].chars().next().unwrap();
        end = idx + next.len_utf8();
    }
    (start, end)
}

fn compute_range<P: core_text::Paragraph>(
    selection: &Selection,
    block_id: u64,
    paragraph: &P,
    plain: &str,
    bounds: Rectangle,
) -> Option<(usize, usize)> {
    if plain.is_empty() {
        return None;
    }
    let inner = selection.0.borrow();
    if let Some(explicit) = inner.explicit {
        if explicit.block_id == block_id {
            let s = clamp_char_boundary(plain, explicit.start);
            let e = clamp_char_boundary(plain, explicit.end);
            return (s < e).then_some((s, e));
        }
        return None;
    }
    let drag = inner.drag?;
    if drag.anchor.distance(drag.current) < 2.0 {
        return None;
    }
    let (top, bottom) = if drag.anchor.y < drag.current.y
        || ((drag.anchor.y - drag.current.y).abs() < 1.0 && drag.anchor.x <= drag.current.x)
    {
        (drag.anchor, drag.current)
    } else {
        (drag.current, drag.anchor)
    };

    let y_min = bounds.y;
    let y_max = bounds.y + bounds.height;

    if bottom.y < y_min || top.y > y_max {
        return None;
    }

    let top_in = top.y >= y_min && top.y <= y_max;
    let bot_in = bottom.y >= y_min && bottom.y <= y_max;

    let (start, end) = match (top_in, bot_in) {
        (false, false) => (0, plain.len()),
        (true, false) => (hit_byte_offset(paragraph, plain, bounds, top), plain.len()),
        (false, true) => (0, hit_byte_offset(paragraph, plain, bounds, bottom)),
        (true, true) => {
            let a = hit_byte_offset(paragraph, plain, bounds, top);
            let b = hit_byte_offset(paragraph, plain, bounds, bottom);
            if a <= b { (a, b) } else { (b, a) }
        }
    };
    (start < end).then_some((start, end))
}

impl<Link, Message> Widget<Message, Theme, Renderer> for SelectableRich<'_, Link, Message>
where
    Link: Clone + 'static,
{
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<State<Link, <Renderer as core_text::Renderer>::Paragraph>>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(State::<Link, <Renderer as core_text::Renderer>::Paragraph> {
            block_id: NEXT_BLOCK_ID.fetch_add(1, Ordering::Relaxed),
            spans: Vec::new(),
            plain: String::new(),
            span_pressed: None,
            press_pos: None,
            paragraph: Default::default(),
            last_revision: 0,
            cached_range: None,
        })
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree
            .state
            .downcast_mut::<State<Link, <Renderer as core_text::Renderer>::Paragraph>>();
        let spans = self.spans.as_slice();
        let line_height = self.line_height;
        let size = self.size;
        let font = self.font;

        layout::sized(limits, self.width, self.height, |limits| {
            let bounds = limits.max();
            let size = size.unwrap_or_else(|| core_text::Renderer::default_size(renderer));
            let font = font.unwrap_or_else(|| core_text::Renderer::default_font(renderer));

            let build = || core_text::Text {
                content: spans,
                bounds,
                size,
                line_height,
                font,
                align_x: Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: Shaping::Advanced,
                wrapping: Wrapping::WordOrGlyph,
                ellipsize: core_text::Ellipsize::default(),
            };

            if state.spans != spans {
                state.paragraph = <Renderer as core_text::Renderer>::Paragraph::with_spans(build());
                state.spans = spans.iter().cloned().map(Span::to_static).collect();
                state.plain.clear();
                for span in spans {
                    state.plain.push_str(span.text.as_ref());
                }
            } else {
                match state.paragraph.compare(core_text::Text {
                    content: (),
                    bounds,
                    size,
                    line_height,
                    font,
                    align_x: Alignment::Default,
                    align_y: alignment::Vertical::Top,
                    shaping: Shaping::Advanced,
                    wrapping: Wrapping::WordOrGlyph,
                    ellipsize: core_text::Ellipsize::default(),
                }) {
                    core_text::Difference::None => {}
                    core_text::Difference::Bounds => state.paragraph.resize(bounds),
                    core_text::Difference::Shape => {
                        state.paragraph =
                            <Renderer as core_text::Renderer>::Paragraph::with_spans(build());
                    }
                }
            }

            state.paragraph.min_bounds()
        })
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree
            .state
            .downcast_mut::<State<Link, <Renderer as core_text::Renderer>::Paragraph>>();

        if self.on_link_click.is_some() {
            let was_hovered = self.hovered_link.is_some();
            if let Some(local) = cursor.position_in(bounds) {
                self.hovered_link = state.paragraph.hit_span(local).and_then(|idx| {
                    if self.spans.get(idx)?.link.is_some() {
                        Some(idx)
                    } else {
                        None
                    }
                });
            } else {
                self.hovered_link = None;
            }
            if was_hovered != self.hovered_link.is_some() {
                shell.request_redraw();
            }
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position_over(bounds) {
                    state.span_pressed = self.hovered_link;
                    state.press_pos = Some(pos);
                    let count = self.selection.begin_click(pos);
                    match count {
                        2 => {
                            let idx = hit_byte_offset(&state.paragraph, &state.plain, bounds, pos);
                            let (start, end) = word_bounds(&state.plain, idx);
                            self.selection.set_explicit(state.block_id, start, end);
                        }
                        3 => {
                            self.selection.set_explicit(state.block_id, 0, state.plain.len());
                        }
                        _ => {}
                    }
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(pos) = cursor.position() {
                    if self.selection.update_drag(pos) {
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(press_pos) = state.press_pos.take() {
                    if let Some(text) = self.selection.collect_text() {
                        clipboard.write(clipboard::Kind::Primary, text);
                    }
                    let short_click = cursor
                        .position()
                        .is_none_or(|p| press_pos.distance(p) < 4.0);
                    if short_click
                        && let Some(on_link) = &self.on_link_click
                        && let Some(span_idx) = state.span_pressed
                        && Some(span_idx) == self.hovered_link
                        && let Some(link) = self.spans.get(span_idx).and_then(|s| s.link.clone())
                    {
                        shell.publish(on_link(link));
                    }
                }
                state.span_pressed = None;
                self.selection.end_drag();
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character(c),
                modifiers,
                ..
            }) if modifiers.command()
                && !modifiers.shift()
                && !modifiers.alt()
                && c.eq_ignore_ascii_case("c") =>
            {
                if let Some(text) = self.selection.collect_text() {
                    clipboard.write(clipboard::Kind::Standard, text.clone());
                    spawn_wl_copy(text);
                    self.selection.mark_copied();
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            _ => {}
        }

        let rev = self.selection.0.borrow().revision;
        if rev != state.last_revision {
            state.last_revision = rev;
            state.cached_range =
                compute_range(&self.selection, state.block_id, &state.paragraph, &state.plain, bounds);
            let slice = state
                .cached_range
                .and_then(|(s, e)| state.plain.get(s..e));
            self.selection.sync_entry(state.block_id, bounds, slice);
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }

        let state = tree
            .state
            .downcast_ref::<State<Link, <Renderer as core_text::Renderer>::Paragraph>>();
        let translation = layout.position() - Point::ORIGIN;

        let text_color = self.color.unwrap_or(defaults.text_color);

        // 1. Span inline backgrounds (e.g. inline code pills) & decorations.
        for (index, span) in self.spans.iter().enumerate() {
            let is_hovered_link = self.on_link_click.is_some() && Some(index) == self.hovered_link;
            if span.highlight.is_some() || span.underline || span.strikethrough || is_hovered_link {
                let regions = state.paragraph.span_bounds(index);
                if let Some(highlight) = span.highlight {
                    for region in &regions {
                        let rect = Rectangle::new(
                            region.position() - Vector::new(span.padding.left, span.padding.top),
                            region.size() + Size::new(span.padding.x(), span.padding.y()),
                        );
                        renderer::Renderer::fill_quad(
                            renderer,
                            Quad {
                                bounds: rect + translation,
                                border: highlight.border,
                                ..Default::default()
                            },
                            highlight.background,
                        );
                    }
                }
                if span.underline || span.strikethrough || is_hovered_link {
                    let size = span
                        .size
                        .or(self.size)
                        .unwrap_or_else(|| core_text::Renderer::default_size(renderer));
                    let line_height = span
                        .line_height
                        .unwrap_or(self.line_height)
                        .to_absolute(size);
                    let color = span.color.unwrap_or(text_color);
                    let baseline =
                        translation + Vector::new(0.0, size.0 + (line_height.0 - size.0) / 2.0);
                    if span.underline || is_hovered_link {
                        for region in &regions {
                            renderer::Renderer::fill_quad(
                                renderer,
                                Quad {
                                    bounds: Rectangle::new(
                                        region.position() + baseline - Vector::new(0.0, size.0 * 0.08),
                                        Size::new(region.width, 1.0),
                                    ),
                                    ..Default::default()
                                },
                                color,
                            );
                        }
                    }
                    if span.strikethrough {
                        for region in &regions {
                            renderer::Renderer::fill_quad(
                                renderer,
                                Quad {
                                    bounds: Rectangle::new(
                                        region.position() + baseline - Vector::new(0.0, size.0 / 2.0),
                                        Size::new(region.width, 1.0),
                                    ),
                                    ..Default::default()
                                },
                                color,
                            );
                        }
                    }
                }
            }
        }

        // 2. Selection highlight quads.
        let range = compute_range(
            &self.selection,
            state.block_id,
            &state.paragraph,
            &state.plain,
            bounds,
        );
        if let Some((start, end)) = range {
            let sel_bg = if self.dark {
                Color::from_rgba8(96, 165, 250, 0.34)
            } else {
                Color::from_rgba8(0, 92, 254, 0.22)
            };
            let rects = state.paragraph.highlight(
                0,
                (start, core_text::Affinity::After),
                (end, core_text::Affinity::Before),
            );
            for rect in rects {
                renderer::Renderer::fill_quad(
                    renderer,
                    Quad {
                        bounds: rect + translation,
                        border: Border {
                            radius: 3.0.into(),
                            ..Border::default()
                        },
                        ..Default::default()
                    },
                    Background::Color(sel_bg),
                );
            }
        }

        // 3. Rendered paragraph glyphs.
        core_text::Renderer::fill_paragraph(
            renderer,
            &state.paragraph,
            bounds.position(),
            text_color,
            *viewport,
        );
    }
}

impl<'a, Link, Message> From<SelectableRich<'a, Link, Message>>
    for Element<'a, Message, Theme, Renderer>
where
    Link: Clone + 'static,
    Message: 'a,
{
    fn from(widget: SelectableRich<'a, Link, Message>) -> Self {
        Element::new(widget)
    }
}

/// Custom Markdown viewer whose paragraphs, headings, lists, quotes, and tables are all selectable.
pub(crate) struct SelectableMarkdownViewer {
    pub(crate) selection: Selection,
    pub(crate) dark: bool,
}

impl<'a> markdown::Viewer<'a, crate::Message, Theme, Renderer> for SelectableMarkdownViewer {
    fn on_link_click(url: markdown::Uri) -> crate::Message {
        crate::Message::LinkClicked(url.to_string())
    }

    fn heading(
        &self,
        settings: markdown::Settings,
        level: &'a markdown::HeadingLevel,
        text: &'a markdown::Text,
        index: usize,
    ) -> Element<'a, crate::Message, Theme, Renderer> {
        let size = match level {
            markdown::HeadingLevel::H1 => settings.h1_size,
            markdown::HeadingLevel::H2 => settings.h2_size,
            markdown::HeadingLevel::H3 => settings.h3_size,
            markdown::HeadingLevel::H4 => settings.h4_size,
            markdown::HeadingLevel::H5 => settings.h5_size,
            markdown::HeadingLevel::H6 => settings.h6_size,
        };
        let mut w = SelectableRich::with_spans(
            text.spans(settings.style),
            self.selection.clone(),
            self.dark,
        )
        .size(size)
        .line_height(LineHeight::Relative(1.4))
        .font(crate::views::semibold())
        .width(Length::Fill)
        .on_link_click(Self::on_link_click);
        let _ = &mut w;
        container(w)
            .padding([if index > 0 { 10.0 } else { 0.0 }, 0.0, 2.0, 0.0])
            .into()
    }

    fn paragraph(
        &self,
        settings: markdown::Settings,
        text: &markdown::Text,
    ) -> Element<'a, crate::Message, Theme, Renderer> {
        SelectableRich::with_spans(text.spans(settings.style), self.selection.clone(), self.dark)
            .size(settings.text_size)
            .line_height(LineHeight::Relative(1.55))
            .width(Length::Fill)
            .on_link_click(Self::on_link_click)
            .into()
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        code: &'a str,
        _lines: &'a [markdown::Text],
    ) -> Element<'a, crate::Message, Theme, Renderer> {
        let code_size = (settings.text_size.0 - 1.5).max(10.5);
        code_block_view(
            language.unwrap_or(""),
            code,
            code_size,
            self.selection.clone(),
            self.dark,
        )
    }

    fn table(
        &self,
        settings: markdown::Settings,
        columns: &'a [markdown::Column],
        rows: &'a [markdown::Row],
    ) -> Element<'a, crate::Message, Theme, Renderer> {
        if columns.is_empty() {
            return Space::new().into();
        }
        let weights: Vec<u16> = columns
            .iter()
            .enumerate()
            .map(|(col_idx, col)| {
                let mut max_w = items_display_width(&col.header, settings.style);
                for r in rows {
                    if let Some(cell) = r.cells.get(col_idx) {
                        max_w = max_w.max(items_display_width(cell, settings.style));
                    }
                }
                ((max_w as f32).sqrt().round() as u16).clamp(3, 10)
            })
            .collect();

        let dark = self.dark;
        let border_color = if dark {
            Color { r: 1.0, g: 1.0, b: 1.0, a: 0.12 }
        } else {
            Color::from_rgb8(0xd8, 0xde, 0xe4)
        };
        let header_bg = if dark {
            Color::from_rgb8(0x16, 0x1b, 0x22)
        } else {
            Color::from_rgb8(0xf6, 0xf8, 0xfa)
        };

        let make_divider = move || {
            container(Space::new().height(Length::Fixed(1.0)))
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(border_color)),
                    ..Default::default()
                })
        };

        let mut header_row = Row::new().width(Length::Fill);
        for (i, col) in columns.iter().enumerate() {
            let cell: Element<'a, crate::Message, Theme, Renderer> = if col.header.is_empty() {
                Space::new().into()
            } else {
                markdown::items(self, settings, &col.header)
            };
            header_row = header_row.push(
                container(cell)
                    .width(Length::FillPortion(weights[i]))
                    .padding([8, 10]),
            );
        }

        let mut table_col = Column::new()
            .width(Length::Fill)
            .push(
                container(header_row)
                    .width(Length::Fill)
                    .style(move |_theme: &Theme| container::Style {
                        background: Some(Background::Color(header_bg)),
                        ..Default::default()
                    }),
            );

        for r in rows {
            table_col = table_col.push(make_divider());
            let mut data_row = Row::new().width(Length::Fill);
            for (i, &weight) in weights.iter().enumerate() {
                let cell: Element<'a, crate::Message, Theme, Renderer> =
                    match r.cells.get(i).filter(|items| !items.is_empty()) {
                        Some(items) => markdown::items(self, settings, items),
                        None => Space::new().into(),
                    };
                data_row = data_row.push(
                    container(cell)
                        .width(Length::FillPortion(weight))
                        .padding([8, 10]),
                );
            }
            table_col = table_col.push(data_row);
        }

        let card = container(table_col)
            .width(Length::Fill)
            .clip(true)
            .style(move |_theme: &Theme| container::Style {
                border: Border {
                    color: border_color,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            });

        container(card).width(Length::Fill).padding([4, 0]).into()
    }
}

fn text_display_width(text: &markdown::Text, style: markdown::Style) -> usize {
    text.spans(style)
        .iter()
        .flat_map(|span| span.text.chars())
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum()
}

fn items_display_width(items: &[markdown::Item], style: markdown::Style) -> usize {
    items
        .iter()
        .map(|item| match item {
            markdown::Item::Paragraph(t) | markdown::Item::Heading(_, t) => {
                text_display_width(t, style)
            }
            markdown::Item::CodeBlock { code, .. } => code
                .chars()
                .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                .sum(),
            markdown::Item::Quote(inner) => items_display_width(inner, style),
            _ => 8,
        })
        .max()
        .unwrap_or(0)
}

fn display_lang_name(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" => fl!("code"),
        "sh" | "bash" | "zsh" | "shell" => "Bash".into(),
        "rs" | "rust" => "Rust".into(),
        "py" | "python" => "Python".into(),
        "js" | "javascript" => "JavaScript".into(),
        "ts" | "typescript" => "TypeScript".into(),
        "tsx" => "TSX".into(),
        "jsx" => "JSX".into(),
        "json" => "JSON".into(),
        "toml" => "TOML".into(),
        "yaml" | "yml" => "YAML".into(),
        "sql" => "SQL".into(),
        "html" => "HTML".into(),
        "css" => "CSS".into(),
        "c" => "C".into(),
        "cpp" | "c++" | "cxx" => "C++".into(),
        "go" => "Go".into(),
        "diff" => "Diff".into(),
        "text" | "txt" | "plain" => fl!("activity-receipt-result-text"),
        _ => {
            let mut chars = trimmed.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => fl!("code"),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct CodePalette {
    plain: Color,
    keyword: Color,
    string: Color,
    comment: Color,
    number: Color,
    variable: Color,
    added: Color,
    removed: Color,
}

fn code_palette(dark: bool) -> CodePalette {
    if dark {
        CodePalette {
            plain: Color::from_rgb8(0xe6, 0xed, 0xf3),
            keyword: Color::from_rgb8(0xd2, 0xa8, 0xff),
            string: Color::from_rgb8(0xa5, 0xd6, 0xff),
            comment: Color::from_rgb8(0x8b, 0x94, 0x9e),
            number: Color::from_rgb8(0x79, 0xc0, 0xff),
            variable: Color::from_rgb8(0xff, 0xa6, 0x57),
            added: Color::from_rgb8(0x7e, 0xe7, 0x87),
            removed: Color::from_rgb8(0xff, 0xa1, 0x98),
        }
    } else {
        CodePalette {
            plain: Color::from_rgb8(0x1f, 0x23, 0x28),
            keyword: Color::from_rgb8(0x82, 0x50, 0xdf),
            string: Color::from_rgb8(0x0a, 0x30, 0x69),
            comment: Color::from_rgb8(0x6e, 0x77, 0x81),
            number: Color::from_rgb8(0x05, 0x50, 0xae),
            variable: Color::from_rgb8(0x95, 0x38, 0x00),
            added: Color::from_rgb8(0x11, 0x63, 0x29),
            removed: Color::from_rgb8(0x82, 0x07, 0x1e),
        }
    }
}

fn is_keyword(lang: &str, word: &str) -> bool {
    match lang {
        "sh" | "bash" | "zsh" | "shell" => matches!(
            word,
            "if" | "then" | "else" | "elif" | "fi" | "for" | "in" | "do" | "done"
                | "while" | "until" | "case" | "esac" | "function" | "local" | "export"
                | "return" | "exit" | "trap" | "set" | "sudo" | "bash" | "sh" | "true" | "false"
        ),
        "rs" | "rust" => matches!(
            word,
            "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "impl" | "trait" | "for"
                | "in" | "if" | "else" | "match" | "return" | "use" | "mod" | "const"
                | "static" | "async" | "await" | "where" | "type" | "self" | "Self"
                | "true" | "false" | "while" | "loop" | "break" | "continue" | "crate" | "super"
        ),
        "py" | "python" => matches!(
            word,
            "def" | "class" | "import" | "from" | "as" | "if" | "elif" | "else" | "for"
                | "in" | "while" | "return" | "yield" | "try" | "except" | "finally"
                | "with" | "async" | "await" | "pass" | "break" | "continue" | "and"
                | "or" | "not" | "is" | "None" | "True" | "False" | "lambda" | "raise"
        ),
        "js" | "javascript" | "ts" | "typescript" | "tsx" | "jsx" => matches!(
            word,
            "function" | "const" | "let" | "var" | "return" | "if" | "else" | "for" | "while"
                | "import" | "export" | "from" | "default" | "async" | "await" | "class"
                | "interface" | "type" | "new" | "try" | "catch" | "throw" | "true"
                | "false" | "null" | "undefined"
        ),
        "json" => matches!(word, "true" | "false" | "null"),
        "sql" => matches!(
            word.to_ascii_uppercase().as_str(),
            "SELECT" | "FROM" | "WHERE" | "INSERT" | "INTO" | "UPDATE" | "DELETE"
                | "JOIN" | "LEFT" | "RIGHT" | "ON" | "AND" | "OR" | "ORDER" | "BY"
                | "GROUP" | "LIMIT" | "AS" | "CREATE" | "TABLE" | "DROP" | "VALUES"
        ),
        _ => matches!(
            word,
            "if" | "else" | "for" | "while" | "return" | "true" | "false" | "null"
        ),
    }
}

fn highlight_code_line(lang: &str, line: &str, dark: bool) -> Vec<Span<'static, (), Font>> {
    let pal = code_palette(dark);
    let mono = cosmic::font::mono();
    if line.is_empty() {
        return vec![Span::new(" ").font(mono).color(pal.plain)];
    }

    let lower = lang.trim().to_ascii_lowercase();
    if lower == "diff" {
        let color = if line.starts_with('+') && !line.starts_with("+++") {
            pal.added
        } else if line.starts_with('-') && !line.starts_with("---") {
            pal.removed
        } else if line.starts_with("@@") {
            pal.keyword
        } else {
            pal.plain
        };
        return vec![Span::new(line.to_string()).font(mono).color(color)];
    }
    if matches!(lower.as_str(), "text" | "txt" | "plain") {
        return vec![Span::new(line.to_string()).font(mono).color(pal.plain)];
    }

    let is_shell = matches!(lower.as_str(), "sh" | "bash" | "zsh" | "shell");
    let hash_comment = is_shell || matches!(lower.as_str(), "py" | "python" | "toml" | "yaml" | "yml");
    let slash_comment = matches!(
        lower.as_str(),
        "rs" | "rust" | "js" | "javascript" | "ts" | "typescript" | "tsx" | "jsx" | "c" | "cpp" | "c++" | "go"
    );

    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;

    let push = |spans: &mut Vec<Span<'static, (), Font>>, slice: &str, color: Color| {
        if !slice.is_empty() {
            spans.push(Span::new(slice.to_string()).font(mono).color(color));
        }
    };

    while i < bytes.len() {
        let b = bytes[i];
        // Comments
        if hash_comment && b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            push(&mut spans, &line[i..], pal.comment);
            break;
        }
        if slash_comment && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            push(&mut spans, &line[i..], pal.comment);
            break;
        }
        // Quoted strings
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && quote != b'\'' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            push(&mut spans, &line[start..i], pal.string);
            continue;
        }
        // Shell variables ($VAR / ${VAR})
        if is_shell && b == b'$' {
            let start = i;
            i += 1;
            if i < bytes.len() && bytes[i] == b'{' {
                while i < bytes.len() && bytes[i] != b'}' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
            }
            push(&mut spans, &line[start..i], pal.variable);
            continue;
        }
        // CLI flags in shell (-m, --flag)
        if is_shell
            && b == b'-'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            && i + 1 < bytes.len()
            && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'-')
        {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push(&mut spans, &line[start..i], pal.number);
            continue;
        }
        // Numbers
        if b.is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_hexdigit() || matches!(bytes[i], b'.' | b'_' | b'x' | b'X'))
            {
                i += 1;
            }
            push(&mut spans, &line[start..i], pal.number);
            continue;
        }
        // Identifiers / keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let color = if is_keyword(&lower, word) {
                pal.keyword
            } else if !is_shell
                && word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && word.len() > 1
            {
                pal.variable
            } else {
                pal.plain
            };
            push(&mut spans, word, color);
            continue;
        }
        // Advance one UTF-8 char
        let ch = line[i..].chars().next().unwrap();
        let next = i + ch.len_utf8();
        push(&mut spans, &line[i..next], pal.plain);
        i = next;
    }

    spans
}

/// Renders a GitHub Copilot-style rounded code card with header, language name,
/// Copy button, and syntax-highlighted selectable lines.
pub(crate) fn code_block_view<'a>(
    lang: &str,
    code: &str,
    code_size: f32,
    selection: Selection,
    dark: bool,
) -> Element<'a, crate::Message, Theme, Renderer> {
    let lang_label = display_lang_name(lang);
    let header = cosmic::widget::Row::new()
        .push(crate::views::muted(lang_label, (code_size - 0.5).max(11.0)))
        .push(cosmic::widget::space::horizontal())
        .push(crate::views::icon_button(
            crate::icons::COPY,
            13,
            26.0,
            crate::styles::Btn::Ghost,
            Some(crate::Message::CopyText(code.to_string())),
        ))
        .align_y(cosmic::iced::Alignment::Center);

    let line_widgets = code.split('\n').map(|line| {
        let spans = highlight_code_line(lang, line, dark);
        Element::new(
            SelectableRich::with_spans(spans, selection.clone(), dark)
                .size(code_size)
                .line_height(LineHeight::Relative(1.5))
                .font(cosmic::font::mono())
                .width(Length::Fill),
        )
    });

    let body = column(line_widgets).spacing(0).width(Length::Fill);

    let block = cosmic::widget::Column::new()
        .push(container(header).padding([6, 10, 2, 14]))
        .push(container(body).padding([4, 14, 12, 14]).width(Length::Fill))
        .width(Length::Fill);

    container(block)
        .width(Length::Fill)
        .class(cosmic::theme::Container::custom(crate::styles::code_block))
        .into()
}
