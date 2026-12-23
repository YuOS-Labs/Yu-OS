use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::super::backend::ReviewDecision;
use super::super::state::{clean_text, App};

fn body(app: &App, width: u16) -> Vec<Line<'static>> {
    let Some(request) = app.current_approval() else {
        return Vec::new();
    };
    let fields = [
        (
            format!(
                "{}  [{}]",
                clean_text(&request.label),
                clean_text(request.risk.as_deref().unwrap_or("unclassified")).to_uppercase()
            ),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        (
            format!("Target: {}", clean_text(&request.target)),
            Style::default(),
        ),
        (
            clean_text(&request.description),
            Style::default().fg(Color::Gray),
        ),
    ];
    fields
        .into_iter()
        .flat_map(|(text, style)| {
            wrap(&text, width)
                .into_iter()
                .map(move |line| Line::styled(line, style))
        })
        .collect()
}

fn wrap(text: &str, width: u16) -> Vec<String> {
    let width = usize::from(width.max(1));
    let mut lines = Vec::new();
    for original in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in original.split_inclusive(char::is_whitespace) {
            let word_width = UnicodeWidthStr::width(word);
            if used > 0 && word_width <= width && used + word_width > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            for character in word.chars() {
                let columns = character.width().unwrap_or(0);
                if used > 0 && used + columns > width {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push(character);
                used += columns;
            }
        }
        lines.push(line);
    }
    lines
}

fn actions(app: &App, width: u16) -> Vec<(ReviewDecision, &'static str, Color)> {
    app.approval_choices()
        .iter()
        .map(|decision| match decision {
            ReviewDecision::ApproveOnce => (*decision, "[a] Authorize once", Color::Magenta),
            ReviewDecision::ApproveSession if width >= 38 => (
                *decision,
                "[s] Authorize for session, any target",
                Color::Magenta,
            ),
            ReviewDecision::ApproveSession => (*decision, "[s] All this session", Color::Magenta),
            ReviewDecision::Deny => (*decision, "[d] Deny", Color::Red),
        })
        .collect()
}

fn action_rows(app: &App, width: u16) -> u16 {
    let actions = actions(app, width);
    let columns: usize = actions.iter().map(|(_, text, _)| text.len() + 2).sum();
    if columns - 2 <= usize::from(width) {
        1
    } else {
        actions.len() as u16
    }
}

pub(super) fn height(width: u16, app: &App) -> u16 {
    let inner_width = width.saturating_sub(2);
    let content = body(app, inner_width).len().min(usize::from(u16::MAX)) as u16;
    content
        .saturating_add(action_rows(app, inner_width))
        .saturating_add(2)
}

pub(super) fn scroll_limit(area: Rect, app: &App) -> u16 {
    let inner = Block::default().borders(Borders::ALL).inner(area);
    let visible = inner.height.saturating_sub(action_rows(app, inner.width));
    body(app, inner.width)
        .len()
        .saturating_sub(usize::from(visible))
        .min(usize::from(u16::MAX)) as u16
}

pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &App, block: Block<'_>) {
    let inner = block.inner(area);
    let lines = body(app, inner.width);
    let controls = action_rows(app, inner.width).min(inner.height);
    let content_height = inner.height.saturating_sub(controls);
    let max_scroll = lines.len().saturating_sub(usize::from(content_height));
    let offset = usize::from(app.approval_scroll).min(max_scroll);
    let title = if max_scroll > 0 {
        format!(
            " Permission {}-{}/{} PgUp/PgDn ",
            offset + 1,
            (offset + usize::from(content_height)).min(lines.len()),
            lines.len(),
        )
    } else {
        " Permission ".to_string()
    };
    frame.render_widget(block.title(title), area);
    let content = Rect::new(inner.x, inner.y, inner.width, content_height);
    frame.render_widget(
        Paragraph::new(lines).scroll((offset.min(usize::from(u16::MAX)) as u16, 0)),
        content,
    );
    let buttons = actions(app, inner.width)
        .into_iter()
        .map(|(decision, text, color)| {
            let style = if app.approval_choice == decision {
                Style::default()
                    .fg(Color::White)
                    .bg(color)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            Span::styled(text, style)
        });
    let actions: Vec<Line> = if controls == 1 {
        vec![Line::from(
            buttons
                .flat_map(|button| [button, Span::raw("  ")])
                .collect::<Vec<_>>(),
        )]
    } else {
        buttons.map(Line::from).collect()
    };
    frame.render_widget(
        Paragraph::new(actions),
        Rect::new(inner.x, inner.y + content_height, inner.width, controls),
    );
}
