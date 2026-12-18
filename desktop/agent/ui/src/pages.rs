//! Native counterparts of the Agent Web pages: Inbox and Settings.

use std::collections::HashSet;

use cosmic::app::Task;
use cosmic::iced::{Alignment, Background, Border, Color, Font, Length, Shadow, Vector};
use cosmic::widget::{Column, Row, button, container, scrollable, text};
use cosmic::{Element, Theme, theme, widget};
use serde_json::{Value, json};

use crate::bridge::{self, BridgeEndpoint, SessionSummary, SessionUpdateRequest};
use crate::icons::{self, lucide};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted, semibold};
use crate::{Message as AppMessage, Page};

#[derive(Debug, Clone)]
pub enum Message {
    Inbox(Result<Value, String>),
    UnreadOnly(bool),
    Notify(&'static str, Option<String>),
    Notified(Result<Value, String>),
    ToggleNotice(String),
    HoverNotice(Option<String>),
    NoticeMenu(Option<String>),
    SettingsTab(&'static str),
    ArchivedFetched(Result<Vec<SessionSummary>, String>),
    RestoreArchived(String),
    ArchivedRestored(Result<SessionSummary, String>),
}

#[derive(Default)]
struct Settings {
    tab: &'static str,
    archived: Option<Result<Vec<SessionSummary>, String>>,
    archived_feedback: Option<String>,
}

#[derive(Default)]
pub struct Pages {
    inbox: Option<Result<Value, String>>,
    unread_only: bool,
    toggled_notices: HashSet<String>,
    notice_menu: Option<String>,
    hovered_notice: Option<String>,
    inbox_feedback: Option<String>,
    settings: Settings,
}

fn task<T: Send + 'static>(
    future: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    map: impl Fn(Result<T, String>) -> Message + Send + 'static,
) -> Task<AppMessage> {
    Task::perform(async move { future.await.map_err(|e| format!("{e:#}")) }, move |r| {
        cosmic::Action::App(AppMessage::Pages(map(r)))
    })
}

fn system(
    endpoint: Option<BridgeEndpoint>,
    command: &'static str,
    body: Value,
    map: impl Fn(Result<Value, String>) -> Message + Send + 'static,
) -> Task<AppMessage> {
    match endpoint {
        Some(endpoint) => task(bridge::system_request(endpoint, command, body), map),
        None => Task::none(),
    }
}

fn str_of<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().find_map(|k| value.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty())).unwrap_or("")
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    value.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

// ---------- colours ----------

fn amber(dark: bool) -> Color {
    if dark { Color::from_rgb8(0xfb, 0xbf, 0x24) } else { Color::from_rgb8(0xd9, 0x77, 0x06) }
}
const AMBER_500: Color = Color { r: 0xf5 as f32 / 255.0, g: 0x9e as f32 / 255.0, b: 0x0b as f32 / 255.0, a: 1.0 };

pub(crate) fn boxed(fill: Option<Color>, fg: Color, border: Option<Color>, radius: f32) -> container::Style {
    container::Style {
        text_color: Some(fg),
        background: fill.map(Background::Color),
        border: Border { radius: radius.into(), width: if border.is_some() { 1.0 } else { 0.0 }, color: border.unwrap_or(Color::TRANSPARENT) },
        shadow: Shadow::default(),
        icon_color: Some(fg),
        snap: true,
    }
}

pub(crate) fn style(f: impl Fn(&styles::Palette) -> container::Style + 'static) -> theme::Container<'static> {
    theme::Container::custom(move |t: &Theme| f(&styles::palette(t)))
}

pub(crate) fn hrule<'a>() -> Element<'a, AppMessage> {
    container(widget::Space::new().height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn vrule<'a>() -> Element<'a, AppMessage> {
    container(widget::Space::new().width(Length::Fixed(1.0)))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .class(theme::Container::custom(styles::rule))
        .into()
}

pub(crate) fn title<'a>(label: impl Into<std::borrow::Cow<'a, str>> + 'a) -> widget::Text<'a, Theme> {
    text(label).size(20.0).font(semibold())
}

fn mono() -> Font {
    Font::MONOSPACE
}

/// `sm`-sized shadcn button (h-8, px-3, text-sm).
pub(crate) fn sm_button<'a>(icon: Option<&'static [u8]>, label: &'a str, kind: Btn, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    let mut row = Row::new().spacing(6).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(lucide(icon, 14));
    }
    row = row.push(text(label).size(14.0).font(medium()));
    button::custom(container(row).center_y(Length::Fill))
        .height(Length::Fixed(32.0))
        .padding([0, 12])
        .class(styles::btn(kind))
        .on_press_maybe(on)
        .into()
}

/// Default shadcn button (h-9, px-4, text-sm).
pub(crate) fn md_button<'a>(icon: Option<&'static [u8]>, label: &'a str, kind: Btn, on: Option<AppMessage>) -> button::Button<'a, AppMessage> {
    let mut row = Row::new().spacing(8).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(lucide(icon, 16));
    }
    row = row.push(text(label).size(14.0).font(medium()));
    button::custom(container(row).center_y(Length::Fill))
        .height(Length::Fixed(36.0))
        .padding([0, 16])
        .class(styles::btn(kind))
        .on_press_maybe(on)
}

/// Web page header: `text-xl font-semibold` title, `text-xs` muted subtitle, optional right action.
pub(crate) fn page_header<'a>(heading: &'a str, subtitle: Option<&'a str>, right: Option<Element<'a, AppMessage>>) -> Element<'a, AppMessage> {
    let mut left = Column::new().push(title(heading)).width(Length::Fill);
    if let Some(subtitle) = subtitle {
        left = left.push(muted(subtitle, 12.0));
    }
    let mut row = Row::new().push(left).align_y(Alignment::Center);
    if let Some(right) = right {
        row = row.push(right);
    }
    row.into()
}

/// shadcn `Input` (h-9, px-3, text-sm).
pub(crate) fn text_field<'a>(placeholder: impl Into<String>, value: &'a str) -> widget::TextInput<'a, AppMessage> {
    widget::text_input(placeholder.into(), value).size(14.0).padding([8, 12]).style(styles::input())
}
// ---------- time formatting ----------

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub(crate) fn civil(ms: i64) -> (i64, u32, u32, i64) {
    let days = ms.div_euclid(86_400_000);
    let secs = ms.rem_euclid(86_400_000) / 1000;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d, secs)
}

fn relative(ms: i64) -> String {
    let delta = (crate::session::now_ms() - ms).max(0) / 1000;
    if delta < 60 {
        "Just now".into()
    } else if delta < 3600 {
        format!("{}m", delta / 60)
    } else if delta < 86_400 {
        format!("{}h", delta / 3600)
    } else {
        let (_, m, d, _) = civil(ms);
        format!("{} {d}", MONTHS[m as usize - 1])
    }
}

pub(crate) fn locale(ms: i64) -> String {
    let (y, m, d, secs) = civil(ms);
    let (h, min, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let (h12, ampm) = match h { 0 => (12, "AM"), 1..=11 => (h, "AM"), 12 => (12, "PM"), _ => (h - 12, "PM") };
    format!("{m}/{d}/{y}, {h12}:{min:02}:{s:02} {ampm}")
}

fn parse_time(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(if n < 100_000_000_000 { n * 1000 } else { n });
    }
    let s = value.as_str()?;
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + h * 3600 + mi * 60 + se) * 1000)
}

impl Pages {
    pub fn load(&mut self, page: Page, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        self.notice_menu = None;
        match page {
            Page::Inbox => system(endpoint, "notification.list", json!({"include_dismissed": false, "limit": 100}), Message::Inbox),
            Page::Settings => {
                if self.settings.tab.is_empty() {
                    self.settings.tab = "appearance";
                }
                if self.settings.tab == "archived" {
                    self.load_archived(endpoint)
                } else {
                    Task::none()
                }
            }
            Page::Chat | Page::Automations => Task::none(),
        }
    }

    fn load_archived(&mut self, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        let Some(endpoint) = endpoint else {
            return Task::none();
        };
        task(bridge::fetch_sessions(endpoint, true), Message::ArchivedFetched)
    }

    pub fn update(&mut self, message: Message, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        match message {
            Message::Inbox(r) => self.inbox = Some(r),
            Message::UnreadOnly(v) => self.unread_only = v,
            Message::Notify(command, id) => {
                self.notice_menu = None;
                let body = id.map_or_else(|| json!({}), |id| json!({"id": id}));
                return system(endpoint, command, body, Message::Notified);
            }
            Message::Notified(r) => {
                self.inbox_feedback = r.err();
                return self.load(Page::Inbox, endpoint);
            }
            Message::ToggleNotice(id) => {
                if !self.toggled_notices.remove(&id) {
                    self.toggled_notices.insert(id);
                }
            }
            Message::NoticeMenu(id) => self.notice_menu = id,
            Message::HoverNotice(id) => self.hovered_notice = id,
            other => return self.update_settings(other, endpoint),
        }
        Task::none()
    }

    fn update_settings(&mut self, message: Message, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        match message {
            Message::SettingsTab(tab) => {
                self.settings.tab = tab;
                self.settings.archived_feedback = None;
                if tab == "archived" {
                    return self.load_archived(endpoint);
                }
            }
            Message::ArchivedFetched(result) => {
                self.settings.archived = Some(result);
            }
            Message::RestoreArchived(id) => {
                self.settings.archived_feedback = None;
                if let Some(endpoint) = endpoint {
                    return task(
                        async move {
                            bridge::update_session(
                                endpoint,
                                &id,
                                SessionUpdateRequest {
                                    title: None,
                                    archived: Some(false),
                                },
                            )
                            .await
                        },
                        Message::ArchivedRestored,
                    );
                }
            }
            Message::ArchivedRestored(Ok(summary)) => {
                self.settings.archived_feedback = None;
                if let Some(Ok(list)) = self.settings.archived.as_mut() {
                    list.retain(|item| item.id != summary.id);
                }
                return Task::done(cosmic::Action::App(AppMessage::SessionUpdated(Ok(summary))));
            }
            Message::ArchivedRestored(Err(error)) => {
                self.settings.archived_feedback = Some(error);
            }
            _ => {}
        }
        Task::none()
    }
}

// ---------- views ----------

impl Pages {
    #[allow(clippy::too_many_arguments)]
    pub fn view<'a>(
        &'a self,
        page: Page,
        provider: &str,
        model: &str,
        hostname: &str,
        chat_font_size: f32,
        voice_prefs: crate::overlay::VoicePrefs,
        wake: &'a crate::wake::WakeState,
    ) -> Element<'a, AppMessage> {
        match page {
            Page::Inbox => self.inbox_view(),
            Page::Settings => self.settings_view(provider, model, hostname, chat_font_size, voice_prefs, wake),
            Page::Chat | Page::Automations => widget::Space::new().into(),
        }
    }

    fn inbox_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let (notices, unread) = match &self.inbox {
            Some(Ok(v)) => (list(v, "notifications"), v.get("unread").and_then(Value::as_u64).unwrap_or(0)),
            _ => (Vec::new(), 0),
        };
        let header = Row::new()
            .push(text("Inbox").size(20.0).font(semibold()))
            .push(
                container(muted(format!("{unread} unread"), 11.0))
                    .padding([2, 8])
                    .class(style(|p| boxed(Some(p.secondary), p.muted_foreground, None, 999.0))),
            )
            .push(widget::Space::new().width(Length::Fill))
            .push(
                Row::new()
                    .push(container(widget::Space::new().width(Length::Fixed(6.0)).height(Length::Fixed(6.0))).class(theme::Container::custom(styles::green_dot)))
                    .push(muted("Live", 11.0))
                    .spacing(6)
                    .align_y(Alignment::Center),
            )
            .push(crate::views::icon_button(icons::SETTINGS_2, 16, 32.0, Btn::Ghost, Some(AppMessage::Navigate(Page::Settings))))
            .spacing(12)
            .align_y(Alignment::Center);
        let mut page = Column::new().spacing(24).push(header);
        if let Some(text) = self.inbox_feedback.as_deref().or(match &self.inbox {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        }) {
            page = page.push(
                container(colored(text, 12.0, p.destructive))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(style(|p| boxed(None, p.foreground, Some(p.border), 10.0))),
            );
        }
        let segment = |label: &'static str, active: bool, on: bool| -> Element<'static, AppMessage> {
            let label = text(label).size(12.0).font(medium());
            button::custom(label)
                .padding([4, 12])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, t| segment_style(t, active)),
                    disabled: Box::new(move |t| segment_style(t, active)),
                    hovered: Box::new(move |_, t| segment_style(t, active)),
                    pressed: Box::new(move |_, t| segment_style(t, active)),
                })
                .on_press(AppMessage::Pages(Message::UnreadOnly(on)))
                .into()
        };
        let controls = Row::new()
            .push(
                container(Row::new().push(segment("All", !self.unread_only, false)).push(segment("Unread", self.unread_only, true)))
                    .padding(4)
                    .class(style(|p| boxed(Some(styles::alpha(p.secondary, 0.6)), p.foreground, None, 10.0))),
            )
            .push(widget::Space::new().width(Length::Fill))
            .push(sm_button(Some(icons::CHECK_CHECK), "Mark all read", Btn::Ghost, (unread > 0).then(|| AppMessage::Pages(Message::Notify("notification.read_all", None)))))
            .align_y(Alignment::Center);
        page = page.push(controls);
        let shown: Vec<&Value> = notices.iter().filter(|n| !self.unread_only || str_of(n, &["state"]) == "unread").collect();
        if shown.is_empty() {
            let empty = Column::new()
                .push(
                    container(lucide(icons::INBOX, 20))
                        .center_x(Length::Fixed(48.0))
                        .center_y(Length::Fixed(48.0))
                        .class(style(|p| boxed(Some(styles::alpha(p.secondary, 0.5)), p.muted_foreground, None, 16.0))),
                )
                .push(container(text(if self.unread_only { "Nothing unread" } else { "You're all caught up" }).size(14.0).font(medium())).padding([12, 0, 0, 0]))
                .push(container(muted("New alerts will appear here.", 12.0)).padding([4, 0, 0, 0]))
                .align_x(Alignment::Center);
            page = page.push(
                container(empty)
                    .center_x(Length::Fill)
                    .padding([64, 24])
                    .class(style(|p| boxed(None, p.foreground, Some(p.border), 14.0))),
            );
        } else {
            let mut rows = Column::new();
            for (i, notice) in shown.into_iter().enumerate() {
                if i > 0 {
                    rows = rows.push(hrule());
                }
                rows = rows.push(self.notice_row(notice.clone()));
            }
            page = page.push(
                container(rows)
                    .width(Length::Fill)
                    .class(style(|p| boxed(Some(styles::alpha(p.card, 0.3)), p.foreground, Some(p.border), 14.0))),
            );
        }
        scrollable(container(container(page).max_width(896.0).padding([24, 24])).center_x(Length::Fill))
            .height(Length::Fill)
            .into()
    }

    fn notice_row(&self, n: Value) -> Element<'static, AppMessage> {
        let p = styles::active();
        let id = str_of(&n, &["id"]).to_string();
        let severity = str_of(&n, &["severity"]).to_string();
        let unread = str_of(&n, &["state"]) == "unread";
        let critical = matches!(severity.as_str(), "critical" | "error");
        let expanded = critical != self.toggled_notices.contains(&id);
        let (glyph, fg, bg) = if critical {
            (icons::CIRCLE_ALERT, p.destructive, styles::alpha(p.destructive, 0.1))
        } else if severity == "warning" {
            (icons::TRIANGLE_ALERT, amber(p.dark), styles::alpha(AMBER_500, 0.1))
        } else {
            (icons::BELL, p.muted_foreground, p.secondary)
        };
        let icon_box = container(lucide(glyph, 16))
            .center_x(Length::Fixed(32.0))
            .center_y(Length::Fixed(32.0))
            .class(style(move |_| boxed(Some(bg), fg, None, 10.0)));
        let mut left = Row::new().spacing(8).width(Length::Fill);
        if unread {
            left = left.push(container(container(widget::Space::new().width(Length::Fixed(6.0)).height(Length::Fixed(6.0))).class(style(|p| boxed(Some(p.primary), p.primary, None, 999.0)))).padding([7, 0, 0, 0]));
            left = left.push(text(str_of(&n, &["title"]).to_string()).size(14.0).font(semibold()).width(Length::Fill));
        } else {
            left = left.push(muted(str_of(&n, &["title"]).to_string(), 14.0).font(medium()).width(Length::Fill));
        }
        let mut right = Row::new().spacing(8).align_y(Alignment::Center);
        if let Some(ms) = n.get("updated_at_ms").and_then(Value::as_i64) {
            right = right.push(muted(relative(ms), 11.0));
        }
        if unread {
            right = right.push(
                button::custom(Row::new().push(lucide(icons::MAIL_OPEN, 14)).push(text("Mark read").size(14.0).font(medium())).spacing(6).align_y(Alignment::Center))
                    .height(Length::Fixed(32.0))
                    .padding([0, 8])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(AppMessage::Pages(Message::Notify("notification.read", Some(id.clone())))),
            );
        }
        let more = crate::views::icon_button(icons::ELLIPSIS, 16, 32.0, Btn::Ghost, Some(AppMessage::Pages(Message::NoticeMenu(Some(id.clone())))));
        let more: Element<'static, AppMessage> = if self.notice_menu.as_deref() == Some(id.as_str()) {
            let mut menu = Column::new().spacing(2);
            if str_of(&n, &["state"]) != "acknowledged" {
                menu = menu.push(menu_item(icons::BELL_OFF, "Acknowledge", None, Message::Notify("notification.acknowledge", Some(id.clone()))));
                menu = menu.push(container(hrule()).padding([4, 0]));
            }
            menu = menu.push(menu_item(icons::X, "Dismiss", None, Message::Notify("notification.dismiss", Some(id.clone()))));
            widget::popover(more)
                .popup(container(menu).width(Length::Fixed(176.0)).padding(4).class(theme::Container::custom(styles::card)))
                .position(widget::popover::Position::Bottom)
                .on_close(AppMessage::Pages(Message::NoticeMenu(None)))
                .into()
        } else if self.hovered_notice.as_deref() == Some(id.as_str()) {
            more
        } else {
            widget::Space::new().width(Length::Fixed(32.0)).height(Length::Fixed(32.0)).into()
        };
        right = right.push(more);
        let mut body = Column::new().push(Row::new().push(left).push(right).spacing(12));
        let text_body = str_of(&n, &["body"]).to_string();
        if !text_body.is_empty() {
            body = body.push(container(muted(text_body, 14.0).line_height(1.625)).padding([4, 0, 0, 0]));
        }
        body = body.push(
            container(
                button::custom(Row::new().push(muted("Details", 11.0)).push(lucide(if expanded { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN }, 12)).spacing(4).align_y(Alignment::Center))
                    .padding(0)
                    .class(styles::btn(Btn::Subtle))
                    .on_press(AppMessage::Pages(Message::ToggleNotice(id.clone()))),
            )
            .padding([8, 0, 0, 0]),
        );
        if expanded {
            let mut meta = format!("{} · {}", str_of(&n, &["source"]), str_of(&n, &["kind"]));
            if let Some(count) = n.get("occurrences").and_then(Value::as_u64).filter(|c| *c > 1) {
                meta.push_str(&format!(" · {count} updates"));
            }
            body = body.push(container(muted(meta, 11.0)).padding([8, 0, 0, 0]));
        }
        let hovered = self.hovered_notice.as_deref() == Some(id.as_str());
        let row = container(Row::new().push(container(icon_box).padding([2, 0, 0, 0])).push(body.width(Length::Fill)).spacing(12))
            .padding(16)
            .width(Length::Fill)
            .class(style(move |p| boxed(hovered.then(|| styles::alpha(p.secondary, 0.2)), p.foreground, None, 0.0)));
        widget::mouse_area(row)
            .on_enter(AppMessage::Pages(Message::HoverNotice(Some(id.clone()))))
            .on_exit(AppMessage::Pages(Message::HoverNotice(None)))
            .into()
    }

    fn settings_view<'a>(
        &'a self,
        provider: &str,
        model: &str,
        hostname: &str,
        chat_font_size: f32,
        voice_prefs: crate::overlay::VoicePrefs,
        wake: &'a crate::wake::WakeState,
    ) -> Element<'a, AppMessage> {
        let s = &self.settings;
        let mut nav = Column::new().spacing(2).push(
            container(text("SETTINGS").size(12.0).font(semibold()).class(theme::Text::Color(styles::active().muted_foreground))).padding([0, 8, 8, 8]),
        );
        let item = |key: &'static str, label: &'static str| -> Element<'static, AppMessage> {
            let active = s.tab == key;
            button::custom(text(label).size(14.0))
                .width(Length::Fill)
                .padding([6, 8])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, t| nav_style(t, active, false)),
                    disabled: Box::new(move |t| nav_style(t, active, false)),
                    hovered: Box::new(move |_, t| nav_style(t, active, true)),
                    pressed: Box::new(move |_, t| nav_style(t, active, true)),
                })
                .on_press(AppMessage::Pages(Message::SettingsTab(key)))
                .into()
        };
        nav = nav
            .push(item("appearance", "Appearance"))
            .push(item("wake", "Voice wake"))
            .push(item("archived", "Archived"))
            .push(item("about", "About"));
        let panel = match s.tab {
            "archived" => self.archived_view(),
            "wake" => wake_view(wake),
            "about" => self.about_view(provider, model, hostname),
            _ => self.appearance_view(chat_font_size, voice_prefs),
        };
        Row::new()
            .push(container(nav).width(Length::Fixed(224.0)).height(Length::Fill).padding(12))
            .push(vrule())
            .push(scrollable(panel).height(Length::Fill).width(Length::Fill))
            .into()
    }

    fn appearance_view(
        &self,
        chat_font_size: f32,
        voice_prefs: crate::overlay::VoicePrefs,
    ) -> Element<'_, AppMessage> {
        let px = chat_font_size.round() as u32;

        let mut header_row = Row::new()
            .push(text("Chat font size").size(14.0).font(medium()))
            .push(widget::space::horizontal())
            .push(muted(format!("{px} px"), 12.5))
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        if px != 14 {
            header_row = header_row.push(crate::views::icon_button(
                icons::ROTATE_CCW,
                13,
                26.0,
                Btn::Ghost,
                Some(AppMessage::ResetChatFontSize),
            ));
        }

        let slider_row = Row::new()
            .push(crate::views::icon_button(
                icons::MINUS,
                14,
                28.0,
                Btn::Outline,
                (px > 11).then_some(AppMessage::AdjustChatFontSize(-1.0)),
            ))
            .push(
                widget::slider(11..=24, px, |v| {
                    AppMessage::SetChatFontSize(v as f32)
                })
                .class(styles::slider())
                .width(Length::Fill),
            )
            .push(crate::views::icon_button(
                icons::PLUS,
                14,
                28.0,
                Btn::Outline,
                (px < 24).then_some(AppMessage::AdjustChatFontSize(1.0)),
            ))
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        let preview = container(
            Column::new()
                .push(text("The quick brown fox jumps over the lazy dog.").size(chat_font_size))
                .push(
                    text(format!("let font_size = {px};"))
                        .size((chat_font_size - 1.5).max(10.5))
                        .font(mono()),
                )
                .spacing(6),
        )
        .padding([12, 16])
        .width(Length::Fill)
        .class(theme::Container::custom(styles::code_block));

        let font_card = Column::new()
            .spacing(14)
            .push(header_row)
            .push(slider_row)
            .push(preview);

        let is_orb = voice_prefs.mode == crate::overlay::VoiceHudMode::Orb;
        let mut voice_header = Row::new()
            .push(text("Voice").size(14.0).font(medium()))
            .push(widget::space::horizontal())
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        if is_orb && !voice_prefs.is_default_orb_pos() {
            voice_header = voice_header.push(crate::views::icon_button(
                icons::ROTATE_CCW,
                13,
                26.0,
                Btn::Ghost,
                Some(AppMessage::ResetVoiceOrbPos),
            ));
        }

        let mode_choice = |label: &'static str, selected: bool, mode: crate::overlay::VoiceHudMode| -> Element<'static, AppMessage> {
            button::custom(
                container(text(label).size(13.0).font(if selected { semibold() } else { medium() }))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fixed(34.0))
            .padding([0, 12])
            .class(styles::btn(if selected { Btn::Primary } else { Btn::Outline }))
            .on_press(AppMessage::SetVoiceHudMode(mode))
            .into()
        };

        let mode_row = Row::new()
            .spacing(8)
            .width(Length::Fill)
            .push(mode_choice("Panel", !is_orb, crate::overlay::VoiceHudMode::Panel))
            .push(mode_choice("Floating orb", is_orb, crate::overlay::VoiceHudMode::Orb));

        let mut voice_card = Column::new()
            .spacing(14)
            .push(voice_header)
            .push(mode_row);

        if is_orb {
            let panel_edge = crate::overlay::detect_panel_edge();
            voice_card = voice_card.push(crate::agent_mark::orb_position_picker(
                voice_prefs.orb_x,
                voice_prefs.orb_y,
                panel_edge,
                |x, y, save| AppMessage::SetVoiceOrbPos { x, y, save },
            ));
        }

        let voice_reply_row = Row::new()
            .push(text("Voice reply").size(14.0).font(medium()))
            .push(widget::space::horizontal())
            .push(crate::automations::toggle_switch(
                voice_prefs.voice_reply,
                AppMessage::SetVoiceReply(!voice_prefs.voice_reply),
            ))
            .align_y(Alignment::Center)
            .width(Length::Fill);

        let mut duration_row = Row::new().spacing(6).width(Length::Fill);
        for &(label, value) in crate::overlay::VOICE_HUD_DURATION_OPTIONS {
            let selected = voice_prefs.hud_duration_secs == value;
            duration_row = duration_row.push(
                button::custom(
                    container(text(label).size(12.5).font(if selected { semibold() } else { medium() }))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fixed(32.0))
                .padding([0, 6])
                .class(styles::btn(if selected { Btn::Primary } else { Btn::Outline }))
                .on_press(AppMessage::SetVoiceHudDuration(value)),
            );
        }

        let duration_section = Column::new()
            .spacing(10)
            .push(text("Popup duration").size(14.0).font(medium()))
            .push(duration_row);

        voice_card = voice_card
            .push(hrule())
            .push(voice_reply_row)
            .push(hrule())
            .push(duration_section);

        let avatar_tile = |content: Element<'static, AppMessage>, id: Option<&'static str>| -> Element<'static, AppMessage> {
            let selected = voice_prefs.avatar == id;
            button::custom(container(content).center_x(Length::Fill).center_y(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fixed(44.0))
                .padding(0)
                .class(styles::btn(if selected { Btn::Outline } else { Btn::Ghost }))
                .on_press(AppMessage::SetAgentAvatar(id))
                .into()
        };
        let mut avatar_card = Column::new()
            .spacing(6)
            .push(container(text("Avatar").size(14.0).font(medium())).padding([0, 0, 8, 0]))
            .push(
                Row::new()
                    .spacing(6)
                    .push(avatar_tile(crate::agent_mark::symbol(26.0), None))
                    .push(widget::space::horizontal().width(Length::FillPortion(11))),
            );
        for category in ["human", "animal", "plant"] {
            let mut row = Row::new().spacing(6).width(Length::Fill);
            for a in crate::avatar::all().iter().filter(|a| a.category == category) {
                row = row.push(avatar_tile(
                    crate::avatar::view(a, crate::agent_mark::VoiceOrbPhase::Idle, 36.0),
                    Some(a.id.as_str()),
                ));
            }
            avatar_card = avatar_card.push(row);
        }

        container(
            container(
                Column::new()
                    .spacing(16)
                    .push(title("Appearance"))
                    .push(
                        container(avatar_card)
                            .padding(20)
                            .width(Length::Fill)
                            .class(theme::Container::custom(styles::card)),
                    )
                    .push(
                        container(font_card)
                            .padding(20)
                            .width(Length::Fill)
                            .class(theme::Container::custom(styles::card)),
                    )
                    .push(
                        container(voice_card)
                            .padding(20)
                            .width(Length::Fill)
                            .class(theme::Container::custom(styles::card)),
                    ),
            )
            .max_width(640.0)
            .width(Length::Fill)
            .padding(24),
        )
        .center_x(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn archived_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let mut content = Column::new().spacing(16).push(title("Archived"));
        if let Some(error) = self.settings.archived_feedback.as_deref() {
            content = content.push(colored(error, 12.5, p.destructive));
        }
        let body: Element<'_, AppMessage> = match &self.settings.archived {
            None => container(muted("Loading…", 13.0))
                .padding(20)
                .width(Length::Fill)
                .class(theme::Container::custom(styles::card))
                .into(),
            Some(Err(error)) => container(colored(error, 13.0, p.destructive))
                .padding(20)
                .width(Length::Fill)
                .class(theme::Container::custom(styles::card))
                .into(),
            Some(Ok(items)) if items.is_empty() => container(muted("No archived conversations.", 13.5))
                .padding(20)
                .width(Length::Fill)
                .class(theme::Container::custom(styles::card))
                .into(),
            Some(Ok(items)) => {
                let mut rows = Column::new().spacing(0).width(Length::Fill);
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        rows = rows.push(hrule());
                    }
                    let label = if item.title.trim().is_empty() {
                        item.id.clone()
                    } else {
                        item.title.clone()
                    };
                    let open = button::custom(
                        container(text(label).size(14.0).font(medium()))
                            .center_y(Length::Fill)
                            .width(Length::Fill),
                    )
                    .height(Length::Fixed(36.0))
                    .width(Length::Fill)
                    .padding([0, 8])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(AppMessage::OpenArchivedSession(item.clone()));
                    let restore = sm_button(
                        Some(icons::ARCHIVE_RESTORE),
                        "Restore",
                        Btn::Outline,
                        Some(AppMessage::Pages(Message::RestoreArchived(item.id.clone()))),
                    );
                    rows = rows.push(
                        container(
                            Row::new()
                                .push(open)
                                .push(restore)
                                .spacing(12)
                                .align_y(Alignment::Center)
                                .width(Length::Fill),
                        )
                        .padding([8, 12])
                        .width(Length::Fill),
                    );
                }
                container(rows)
                    .padding([4, 0])
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::card))
                    .into()
            }
        };
        content = content.push(body);
        container(
            container(content)
                .max_width(640.0)
                .width(Length::Fill)
                .padding(24),
        )
        .center_x(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn about_view<'a>(&'a self, provider: &str, model: &str, hostname: &str) -> Element<'a, AppMessage> {
        let row = |label: &'static str, value: String| -> Element<'static, AppMessage> {
            Row::new()
                .push(muted(label, 14.0).width(Length::Fixed(120.0)))
                .push(text(if value.is_empty() { "—".to_string() } else { value }).size(14.0).font(mono()))
                .into()
        };
        let card = Column::new()
            .spacing(8)
            .push(row("Version", env!("CARGO_PKG_VERSION").to_string()))
            .push(row("Hostname", hostname.to_string()))
            .push(row("Provider", provider.to_string()))
            .push(row("Model", model.to_string()));
        container(
            Column::new()
                .push(title("About"))
                .push(container(muted("yu agent web — running locally, served by yu agent serve", 12.0)).padding([4, 0, 0, 0]))
                .push(container(container(card).padding(20).width(Length::Fill).class(theme::Container::custom(styles::card))).padding([16, 0, 0, 0])),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

}

fn menu_item(icon: &'static [u8], label: &'static str, _shortcut: Option<&str>, message: Message) -> Element<'static, AppMessage> {
    button::custom(Row::new().push(lucide(icon, 16)).push(text(label).size(14.0)).spacing(8).align_y(Alignment::Center))
        .width(Length::Fill)
        .padding([6, 8])
        .class(styles::btn(Btn::Ghost))
        .on_press(AppMessage::Pages(message))
        .into()
}

/// Native `<select>` look-alike: bordered trigger with a chevron and a card popup.
pub(crate) fn dropdown<'a>(
    current: Option<String>,
    placeholder: &'a str,
    options: Vec<(String, AppMessage)>,
    open: bool,
    toggle: Option<AppMessage>,
    close: AppMessage,
    width: f32,
    fill: bool,
) -> Element<'a, AppMessage> {
    let label: Element<'a, AppMessage> = match &current {
        Some(l) => text(l.clone()).size(14.0).width(if fill { Length::Fill } else { Length::Shrink }).into(),
        None if fill => text(placeholder).size(14.0).width(Length::Fill).into(),
        None => muted(placeholder, 14.0).into(),
    };
    let trigger = button::custom(
        Row::new()
            .push(label)
            .push(lucide(icons::CHEVRON_DOWN, 16).class(theme::Svg::Custom(std::rc::Rc::new(|t: &Theme| cosmic::iced::widget::svg::Style { color: Some(styles::alpha(styles::palette(t).foreground, 0.5)) }))))
            .spacing(8)
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(if fill { 37.0 } else { 36.0 }))
    .width(if fill { Length::Fill } else { Length::Shrink })
    .padding([0, 12])
    .class(theme::Button::Custom {
        active: Box::new(move |_, t| field_style(t, fill)),
        disabled: Box::new(move |t| field_style(t, fill)),
        hovered: Box::new(move |_, t| field_style(t, fill)),
        pressed: Box::new(move |_, t| field_style(t, fill)),
    })
    .on_press_maybe(toggle);
    if !open {
        return trigger.into();
    }
    let mut menu = Column::new().spacing(2);
    for (label, message) in options {
        let active = current.as_deref() == Some(label.as_str());
        let mut row = Row::new().push(text(label).size(14.0).width(Length::Fill)).align_y(Alignment::Center);
        if active {
            row = row.push(lucide(icons::CHECK, 16));
        }
        menu = menu.push(button::custom(row).width(Length::Fill).padding([6, 8]).class(styles::btn(Btn::Ghost)).on_press(message));
    }
    widget::popover(trigger)
        .popup(container(scrollable(menu).height(Length::Shrink)).max_height(320.0).width(Length::Fixed(width)).padding(4).class(theme::Container::custom(styles::card)))
        .position(widget::popover::Position::Bottom)
        .on_close(close)
        .into()
}
fn field_style(t: &Theme, fill: bool) -> button::Style {
    if fill {
        let p = styles::palette(t);
        button_from(Some(p.background), p.foreground, Some(p.input), 6.0, false)
    } else {
        select_style(t)
    }
}

fn button_from(bg: Option<Color>, fg: Color, border: Option<Color>, radius: f32, shadow: bool) -> button::Style {
    button::Style {
        shadow_offset: if shadow { Vector::new(0.0, 1.0) } else { Vector::ZERO },
        background: bg.map(Background::Color),
        overlay: None,
        border_radius: radius.into(),
        border_width: if border.is_some() { 1.0 } else { 0.0 },
        border_color: border.unwrap_or(Color::TRANSPARENT),
        outline_width: 0.0,
        outline_color: Color::TRANSPARENT,
        icon_color: Some(fg),
        text_color: Some(fg),
    }
}

fn segment_style(t: &Theme, active: bool) -> button::Style {
    let p = styles::palette(t);
    if active {
        button_from(Some(p.background), p.foreground, None, 8.0, true)
    } else {
        button_from(None, p.muted_foreground, None, 8.0, false)
    }
}

fn nav_style(t: &Theme, active: bool, hovered: bool) -> button::Style {
    let p = styles::palette(t);
    let fg = if active { p.foreground } else { styles::alpha(p.foreground, 0.8) };
    let bg = if active { Some(p.sidebar_accent) } else if hovered { Some(styles::alpha(p.sidebar_accent, 0.6)) } else { None };
    button_from(bg, fg, None, 8.0, false)
}

fn select_style(t: &Theme) -> button::Style {
    let p = styles::palette(t);
    button_from(Some(if p.dark { styles::alpha(p.input, 0.3) } else { Color::TRANSPARENT }), p.foreground, Some(p.input), 8.0, false)
}


fn wake_view(wake: &crate::wake::WakeState) -> Element<'_, AppMessage> {
    let p = styles::active();
    let enrolling = wake.is_enrolling();
    let mut name_input = text_field("Name", &wake.draft).width(Length::Fixed(220.0));
    if !enrolling {
        name_input = name_input
            .on_input(AppMessage::WakeName)
            .on_submit(|_| AppMessage::WakeEnabled(true));
    }
    let name_row = Row::new()
        .push(text("Name").size(14.0).font(medium()))
        .push(widget::space::horizontal())
        .push(name_input)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let phrase = format!("Listen for \u{201c}Hey {}\u{201d}", wake.draft.trim());
    let listen_row = Row::new()
        .push(text(phrase).size(14.0).font(medium()))
        .push(widget::space::horizontal())
        .push(crate::automations::toggle_switch(
            wake.is_on() || enrolling,
            if enrolling {
                AppMessage::WakeCancel
            } else {
                AppMessage::WakeEnabled(!wake.is_on())
            },
        ))
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let mut card = Column::new()
        .spacing(14)
        .push(name_row)
        .push(hrule())
        .push(listen_row);

    if let Some((step, prompt)) = wake.prompt() {
        let total = crate::wake::ENROLL_FOLLOW_UPS.len();
        let mut dots = Row::new().spacing(6);
        for index in 1..=total {
            let color = if index < step { p.primary } else { p.border };
            dots = dots.push(
                container(widget::Space::new())
                    .width(Length::Fixed(8.0))
                    .height(Length::Fixed(8.0))
                    .class(style(move |_| container::Style {
                        background: Some(Background::Color(color)),
                        border: Border { radius: 999.0.into(), ..Default::default() },
                        ..Default::default()
                    })),
            );
        }
        card = card.push(hrule()).push(
            Column::new()
                .spacing(12)
                .align_x(Alignment::Center)
                .width(Length::Fill)
                .padding([8, 0])
                .push(muted("Say", 12.5))
                .push(text(format!("\u{201c}{prompt}\u{201d}")).size(20.0).font(semibold()))
                .push(dots)
                .push(sm_button(None, "Cancel", Btn::Ghost, Some(AppMessage::WakeCancel))),
        );
    } else if wake.is_enrolled() {
        card = card.push(hrule()).push(
            Row::new()
                .push(widget::space::horizontal())
                .push(sm_button(None, "Record voice again", Btn::Outline, Some(AppMessage::WakeEnroll)))
                .width(Length::Fill),
        );
    }
    if let Some(error) = wake.error.as_deref() {
        card = card.push(colored(error, 12.5, p.destructive));
    }

    container(
        container(
            Column::new().spacing(16).push(title("Voice wake")).push(
                container(card)
                    .padding(20)
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::card)),
            ),
        )
        .max_width(640.0)
        .width(Length::Fill)
        .padding(24),
    )
    .center_x(Length::Fill)
    .width(Length::Fill)
    .into()
}
