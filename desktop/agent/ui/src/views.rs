use std::collections::{HashMap, HashSet};

use cosmic::iced::advanced::text::EllipsizeHeightLimit;
use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::iced::widget::text::{Ellipsize, Wrapping};
use cosmic::iced::widget::text_editor;
use cosmic::iced::{Alignment, Color, Font, Length, font::Weight};
use cosmic::widget::{Column, Row, button, container, scrollable, text};
use cosmic::{Element, theme, widget};

use crate::agent_mark::{self, Activity};
use crate::presented;
use crate::bridge::{ModelsResponse, SessionSearchHit, ToolCallView, ToolPhase, ToolResultView};
use crate::external::approval::{self, Body, visible};
use crate::fl;
use crate::icons::{self, lucide};
use crate::session::{ChatMessage, ChatRole, HistoryState, LocalSession, MessageSegment, TokenUsage};
use crate::styles::{self, Btn};
use crate::{
    App, CHAT_SCROLL_ID, EDITOR_ID, LIVE_INPUT_ID, Message, Page, SESSION_SEARCH_ID,
    VOICE_SCROLL_ID,
};

const SIDEBAR_WIDTH: f32 = 256.0;
pub(crate) const CONTENT_WIDTH: f32 = 768.0;

fn format_latency(milliseconds: u64) -> String {
    if milliseconds < 1_000 {
        format!("{milliseconds} ms")
    } else {
        format!("{:.1} s", milliseconds as f64 / 1_000.0)
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1_024 {
        format!("{bytes} B")
    } else if bytes < 1_024 * 1_024 {
        format!("{:.1} KiB", bytes as f64 / 1_024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1_024.0 * 1_024.0))
    }
}

fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(crate) fn medium() -> Font {
    Font { weight: Weight::Medium, ..cosmic::font::default() }
}

pub(crate) fn semibold() -> Font {
    Font { weight: Weight::Semibold, ..cosmic::font::default() }
}

pub(crate) fn muted<'a>(label: impl Into<std::borrow::Cow<'a, str>> + 'a, size: f32) -> widget::Text<'a, cosmic::Theme> {
    text(label).size(size).class(theme::Text::Color(styles::active().muted_foreground))
}

pub(crate) fn colored<'a>(label: impl Into<std::borrow::Cow<'a, str>> + 'a, size: f32, color: Color) -> widget::Text<'a, cosmic::Theme> {
    text(label).size(size).class(theme::Text::Color(color))
}

/// Moves the window when dragged and maximizes it on a double click, like the title bar of other Apps.
fn title_bar<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    widget::mouse_area(content)
        .on_drag(Message::DragWindow)
        .on_double_press(Message::ToggleMaximizeWindow)
        .into()
}

pub(crate) fn icon_button(
    icon: &'static [u8],
    icon_size: u16,
    size: f32,
    kind: Btn,
    on_press: Option<Message>,
) -> Element<'static, Message> {
    button::custom(
        container(lucide(icon, icon_size))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .padding(0)
    .class(styles::btn(kind))
    .on_press_maybe(on_press)
    .into()
}

pub(crate) fn circle_icon_button(
    icon: &'static [u8],
    icon_size: u16,
    size: f32,
    kind: Btn,
    on_press: Option<Message>,
) -> Element<'static, Message> {
    button::custom(
        container(lucide(icon, icon_size))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .padding(0)
    .class(styles::circle_btn(kind))
    .on_press_maybe(on_press)
    .into()
}

pub(crate) fn text_button<'a>(
    icon: Option<&'static [u8]>,
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    kind: Btn,
    height: f32,
    on_press: Option<Message>,
) -> button::Button<'a, Message> {
    let mut row = Row::new().spacing(8).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(lucide(icon, 14));
    }
    row = row.push(text(label).size(12.0).font(medium()));
    button::custom(container(row).center_y(Length::Fill))
        .height(Length::Fixed(height))
        .padding([0, 12])
        .class(styles::btn(kind))
        .on_press_maybe(on_press)
}

fn hrule() -> Element<'static, Message> {
    container(widget::Space::new().height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn vrule() -> Element<'static, Message> {
    container(widget::Space::new().width(Length::Fixed(1.0)))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn date_bucket(timestamp: Option<i64>) -> usize {
    use chrono::{Local, TimeZone};
    let Some(timestamp) = timestamp else { return 3 };
    let Some(dt) = chrono::DateTime::from_timestamp_millis(timestamp) else {
        return 3;
    };
    let today = Local::now().date_naive();
    let date = Local.from_utc_datetime(&dt.naive_utc()).date_naive();
    let days = (today - date).num_days();
    match days {
        d if d <= 0 => 0,
        1 => 1,
        d if d <= 7 => 2,
        _ => 3,
    }
}

/// Headings of the `date_bucket`s.
fn bucket_labels() -> [String; 4] {
    [
        fl!("chats-today"),
        fl!("chats-yesterday"),
        fl!("chats-last-week"),
        fl!("chats-older"),
    ]
}

pub(crate) fn take_chars(text: &str, count: usize) -> &str {
    if count == 0 {
        return "";
    }
    match text.char_indices().nth(count) {
        Some((byte_idx, _)) => &text[..byte_idx],
        None => text,
    }
}

/// Two finished steps of the same tool that have nothing more to show than their numbers.
fn same_step(
    (call, result): &(Option<&ToolCallView>, Option<&ToolResultView>),
    (other_call, other_result): &(Option<&ToolCallView>, Option<&ToolResultView>),
) -> bool {
    let plain = |call: &Option<&ToolCallView>, result: &Option<&ToolResultView>| {
        result.is_some_and(|r| !r.is_error && r.error_preview.is_none())
            && !call.is_some_and(|c| {
                matches!(c.name.as_str(), "spawn_agent" | "send_message" | "followup_task" | "interrupt_agent")
            })
    };
    plain(call, result)
        && plain(other_call, other_result)
        && result.map(|r| &r.name) == other_result.map(|r| &r.name)
        && call.map(|c| &c.name) == other_call.map(|c| &c.name)
}

fn tool_call_active(tc: &ToolCallView) -> bool {
    tc.in_progress || matches!(tc.phase, Some(ToolPhase::Preparing | ToolPhase::Running))
}

/// What a tool does, as far as its name tells.
fn tool_activity(name: &str) -> Activity {
    let name = name.to_ascii_lowercase();
    let is = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    if is(&[
        "search_web",
        "search_image",
        "search.web",
        "docs_search",
        "files_search",
        "fs_search",
        "email_search",
    ]) {
        Activity::Searching
    } else if is(&["web_read", "web_scrape", "web_summarize", "page_snapshot", "net_fetch"]) {
        Activity::Reading
    } else if is(&["location"]) {
        Activity::Locating
    } else if is(&["open_app", "launcher_open"]) {
        Activity::Opening
    } else if is(&["desktop_vision", "screenshot"]) {
        Activity::Looking
    } else {
        Activity::Thinking
    }
}

fn voice_activity(tool_calls: &[ToolCallView]) -> (Activity, String) {
    let activity = tool_calls
        .iter()
        .rev()
        .find(|tc| tool_call_active(tc))
        .or_else(|| tool_calls.last())
        .map_or(Activity::Thinking, |tc| tool_activity(&tc.name));
    let label = match activity {
        Activity::Thinking => fl!("voice-working"),
        Activity::Searching => fl!("voice-searching"),
        Activity::Reading => fl!("voice-reading"),
        Activity::Locating => fl!("voice-location"),
        Activity::Opening => fl!("voice-opening"),
        Activity::Looking => fl!("voice-screen"),
    };
    (activity, label)
}

impl App {
    fn route_title(&self) -> std::borrow::Cow<'_, str> {
        if self.spaces.is_visible() {
            self.spaces
                .home()
                .map_or_else(|| fl!("workspaces").into(), |workspace| workspace.name.as_str().into())
        } else if self.activities.is_visible() {
            fl!("activities").into()
        } else if self.memory.is_visible() {
            fl!("memory-center").into()
        } else {
            match self.page {
                Page::Chat if self.sessions.is_active_temporary() => fl!("temporary-chat"),
                Page::Chat if self.active_session().is_some_and(|s| s.archived) => fl!("archived"),
                Page::Chat => fl!("chat"),
                Page::Inbox => fl!("inbox"),
                Page::Automations => fl!("automations"),
                Page::Phone => fl!("connect-phone"),
                Page::Settings => fl!("settings"),
            }
            .into()
        }
    }

    fn page_open(&self) -> bool {
        self.activities.is_visible()
            || self.spaces.is_visible()
            || self.memory.is_visible()
            || self.page != Page::Chat
    }

    pub(super) fn view_standalone(&self) -> Element<'_, Message> {
        let main: Element<'_, Message> = if let Some(workspace) = self.spaces.home() {
            self.spaces
                .home_view(workspace, self.input_card(false), self.workspace_chats(&workspace.id))
        } else if self.spaces.is_visible() {
            self.spaces.list_view()
        } else if self.memory.is_visible() {
            self.memory.view()
        } else if self.activities.is_visible() {
            self.activities.view(self.bridge.endpoint().is_some())
        } else if self.page == Page::Automations {
            self.automations.view()
        } else if self.page == Page::Phone {
            self.phone_connect_view()
        } else if self.page != Page::Chat {
            let (provider, model) = self.bridge.models().map_or(("", ""), |m| (m.provider.as_str(), m.model.as_str()));
            self.pages.view(self.page, provider, model, &self.hostname, self.chat_font_size, self.voice_prefs, &self.wake)
        } else {
            self.chat_page()
        };
        let main = Column::new()
            .push(self.header_bar())
            .push(hrule())
            .push(container(main).width(Length::Fill).height(Length::Fill));
        let mut body = Row::new();
        if self.sidebar_open {
            body = body
                .push(
                    // Rows inside the scrollable miss their own exit when the pointer jumps out.
                    widget::mouse_area(
                        container(self.sidebar_view())
                            .width(Length::Fixed(SIDEBAR_WIDTH))
                            .height(Length::Fill)
                            .class(theme::Container::custom(styles::sidebar)),
                    )
                    .on_exit(Message::LeaveSidebar),
                )
                .push(vrule());
        }
        body = body.push(container(main).width(Length::Fill).height(Length::Fill));
        let mut root = widget::popover(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .class(theme::Container::custom(styles::page)),
        );
        if let Some(dialog) = self.spaces.dialog_view() {
            root = root.popup(dialog).modal(true);
        }
        root.into()
    }

    fn phone_connect_view(&self) -> Element<'_, Message> {
        use crate::pages::title;
        use crate::phone_connect::{Action, Message as Phone, Notice, State};

        let phone = &self.phone_connect;
        let start = |action| Some(Message::Phone(Phone::Start(action)));
        let mut content = Column::new()
            .spacing(12)
            .padding(24)
            .width(Length::Fill);
        content = content.push(title(fl!("connect-phone")));

        match &phone.notice {
            Some(Notice::Connected(name)) => {
                content = content.push(colored(
                    fl!("phone-connected", name = name.as_str()),
                    14.0,
                    styles::active().primary,
                ));
            }
            Some(Notice::Failed { action, error }) => {
                content = content
                    .push(colored(error, 14.0, styles::active().destructive))
                    .push(text_button(
                        Some(icons::REFRESH_CW),
                        fl!("retry"),
                        Btn::Outline,
                        32.0,
                        start(*action),
                    ));
            }
            None => {}
        }

        if !phone.active() {
            content = content
                .push(text(fl!("phone-direct")).size(14.0).font(medium()))
                .push(muted(fl!("phone-lan-hint"), 14.0))
                .push(text_button(
                    Some(icons::WIFI),
                    fl!("phone-lan-pair"),
                    Btn::Primary,
                    36.0,
                    start(Action::Lan),
                ))
                .push(muted(fl!("phone-code-hint"), 14.0))
                .push(text_button(
                    Some(icons::LOCK_KEYHOLE),
                    fl!("phone-code-pair"),
                    Btn::Outline,
                    36.0,
                    start(Action::Code),
                ))
                .push(hrule())
                .push(text(fl!("phone-cloud")).size(14.0).font(medium()));
        }

        match &phone.state {
            State::Checking => {
                content = content.push(muted(fl!("phone-checking"), 14.0));
            }
            State::Unbound => {
                content = content
                    .push(muted(fl!("phone-pair-hint"), 14.0))
                    .push(text_button(
                        Some(icons::GLOBE),
                        fl!("phone-pair"),
                        Btn::Primary,
                        36.0,
                        start(Action::Pair),
                    ));
            }
            State::Bound {
                name,
                phone_count,
                service,
            } => {
                content = content
                    .push(muted(
                        fl!("phone-linked", name = name.as_str(), count = phone_count),
                        14.0,
                    ))
                    .push(if service == "active" {
                        muted(fl!("phone-cloud-active"), 13.0)
                    } else {
                        colored(
                            fl!("phone-cloud-inactive", service = service.as_str()),
                            13.0,
                            styles::active().destructive,
                        )
                    })
                    .push(text_button(
                        Some(icons::GLOBE),
                        fl!("phone-authorize"),
                        Btn::Primary,
                        36.0,
                        start(Action::AuthorizePhone),
                    ));
            }
            State::Starting => {
                content = content.push(muted(fl!("phone-preparing"), 14.0));
            }
            State::WaitingForScan { action, uri } => {
                content = content.push(muted(
                    match action {
                        Action::AuthorizePhone => fl!("phone-scan-authorize"),
                        Action::Lan => fl!("phone-scan-lan"),
                        _ => fl!("phone-scan-pair"),
                    },
                    14.0,
                ));
                if let Ok(code) = qrcode::QrCode::new(uri.as_str().as_bytes()) {
                    let qr = code
                        .render::<qrcode::render::unicode::Dense1x2>()
                        .quiet_zone(true)
                        .build();
                    content = content.push(
                        container(
                            text(qr)
                                .size(8.0)
                                .font(Font::MONOSPACE)
                                .wrapping(Wrapping::None)
                                .class(theme::Text::Color(Color::BLACK)),
                        )
                        .padding(12)
                        .class(theme::Container::custom(styles::qr_surface)),
                    );
                } else {
                    content = content.push(colored(
                        fl!("phone-qr-error"),
                        14.0,
                        styles::active().destructive,
                    ));
                }
                content = content.push(muted(
                    if *action == Action::Lan {
                        fl!("phone-lan-expires")
                    } else {
                        fl!("phone-expires")
                    },
                    13.0,
                ));
            }
            State::WaitingForCode { code, expires_at } => {
                let time = expires_at
                    .with_timezone(&chrono::Local)
                    .format("%H:%M:%S")
                    .to_string();
                content = content
                    .push(muted(fl!("phone-code-enter"), 14.0))
                    .push(text(code.as_str()).font(Font::MONOSPACE).size(28.0))
                    .push(muted(fl!("phone-code-expires", time = time.as_str()), 13.0))
                    .push(muted(fl!("phone-code-serve"), 13.0));
            }
            State::WaitingForPhone(action) => {
                content = content.push(muted(
                    if *action == Action::Code {
                        fl!("phone-code-claimed")
                    } else {
                        fl!("phone-claimed")
                    },
                    14.0,
                ));
            }
            State::Cancelling => {
                content = content.push(muted(fl!("phone-cancelling"), 14.0));
            }
            State::Failed(error) => {
                content = content
                    .push(colored(error.clone(), 14.0, styles::active().destructive))
                    .push(text_button(
                        Some(icons::REFRESH_CW),
                        fl!("phone-refresh"),
                        Btn::Outline,
                        32.0,
                        Some(Message::Navigate(Page::Phone)),
                    ));
            }
        }

        if phone.active() && !matches!(phone.state, State::Cancelling) {
            content = content.push(text_button(
                None,
                fl!("cancel"),
                Btn::Outline,
                32.0,
                Some(Message::Phone(Phone::Cancel)),
            ));
        }
        if !phone.active() && !phone.approvals.is_empty() {
            content = content.push(text(fl!("phone-approvers")).size(14.0).font(medium()));
            for approval in &phone.approvals {
                content = content.push(
                    Row::new()
                        .push(container(text(&approval.name).size(14.0)).width(Length::Fill))
                        .push(text_button(
                            None,
                            fl!("remove"),
                            Btn::Outline,
                            32.0,
                            Some(Message::Phone(Phone::RemoveApproval(approval.id.clone()))),
                        ))
                        .align_y(Alignment::Center),
                );
            }
        }

        container(scrollable(content).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// Fills the space the header's buttons leave, however long the title is.
    fn header_title(&self) -> Element<'_, Message> {
        let one_line = Ellipsize::End(EllipsizeHeightLimit::Lines(1));
        let chat = self.active_session().filter(|_| !self.page_open());
        let workspace = chat
            .and_then(|session| session.workspace_id.as_deref())
            .and_then(|id| self.spaces.get(id));
        let (Some(chat), Some(workspace)) = (chat, workspace) else {
            return text(self.route_title())
                .size(14.0)
                .font(medium())
                .width(Length::Fill)
                .wrapping(Wrapping::None)
                .ellipsize(one_line)
                .into();
        };
        Row::new()
            .push(
                button::custom(text(&workspace.name).size(14.0).wrapping(Wrapping::None).ellipsize(one_line))
                    .padding(0)
                    .class(styles::btn(Btn::Subtle))
                    .on_press(Message::Workspaces(crate::workspaces::Message::Select(workspace.id.clone()))),
            )
            .push(muted("/", 14.0))
            .push(
                text(chat.display_title())
                    .size(14.0)
                    .font(medium())
                    .width(Length::Fill)
                    .wrapping(Wrapping::None)
                    .ellipsize(one_line),
            )
            .width(Length::Fill)
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
    }

    fn header_bar(&self) -> Element<'_, Message> {
        let temp_active = !self.page_open()
            && self.page == Page::Chat
            && self.sessions.is_active_temporary();
        let temp_chat_btn = icon_button(
            icons::MESSAGE_CIRCLE_DASHED,
            16,
            32.0,
            if temp_active { Btn::Primary } else { Btn::Ghost },
            Some(Message::ToggleTemporaryChat),
        );
        let row = Row::new()
            .push(icon_button(icons::MENU, 16, 28.0, Btn::Ghost, Some(Message::ToggleSidebar)))
            .push(container(vrule()).padding([0, 4]).height(Length::Fill))
            .push(self.header_title())
            .push(temp_chat_btn)
            .push(container(vrule()).padding([0, 4]).height(Length::Fill))
            .push(icon_button(icons::WINDOW_MINIMIZE, 16, 32.0, Btn::Ghost, Some(Message::MinimizeWindow)))
            .push(icon_button(
                if self.core.window.is_maximized { icons::WINDOW_RESTORE } else { icons::WINDOW_MAXIMIZE },
                16,
                32.0,
                Btn::Ghost,
                Some(Message::ToggleMaximizeWindow),
            ))
            .push(icon_button(icons::WINDOW_CLOSE, 16, 32.0, Btn::Ghost, Some(Message::CloseWindow)))
            .spacing(8)
            .align_y(Alignment::Center);
        title_bar(
            container(row)
                .height(Length::Fixed(48.0))
                .width(Length::Fill)
                .padding([0, 8, 0, 12]),
        )
    }

    fn chat_page(&self) -> Element<'_, Message> {
        let mut page = Column::new();
        if let Some(status) = self.connection_banner() {
            page = page.push(status).push(hrule());
        }
        page = page.push(
            container(self.active_chat_body(false))
                .width(Length::Fill)
                .height(Length::Fill),
        );
        if !self.auto_scroll {
            let jump = button::custom(
                container(
                    Row::new()
                        .push(lucide(icons::CHEVRON_DOWN, 14))
                        .push(muted(fl!("latest"), 11.5))
                        .spacing(4)
                        .align_y(Alignment::Center),
                )
                .padding([4, 12])
                .class(theme::Container::custom(styles::jump_bottom_pill)),
            )
            .padding(0)
            .class(styles::btn(Btn::Subtle))
            .on_press(Message::ScrollToBottom);
            page = page.push(
                container(jump)
                    .center_x(Length::Fill)
                    .padding([0, 0, 4, 0]),
            );
        }
        let content: Element<'_, Message> = page.push(self.input_card(false)).into();
        cosmic::widget::DndDestination::for_data::<crate::dnd::ChatDrop>(
            content,
            |data, _action| Message::DndDropped(data),
        )
        .drag_id(crate::dnd::CHAT_DND_ID)
        .action(
            cosmic::iced::clipboard::dnd::DndAction::Copy
                | cosmic::iced::clipboard::dnd::DndAction::Move,
        )
        .preferred_action(cosmic::iced::clipboard::dnd::DndAction::Copy)
        .on_enter(|_, _, _| Message::DragHover(true))
        .on_leave(|| Message::DragHover(false))
        .on_file_transfer(Message::FileTransferDropped)
        .into()
    }

    fn connection_banner(&self) -> Option<Element<'_, Message>> {
        let amber = if Self::is_dark() {
            Color::from_rgb8(0xfb, 0xbf, 0x24)
        } else {
            Color::from_rgb8(0xd9, 0x77, 0x06)
        };
        let (label, retry) = if self.bridge.is_connecting() {
            (fl!("bridge-connecting"), false)
        } else if self.bridge.endpoint().is_none() {
            (fl!("bridge-offline"), true)
        } else if self.bridge.models().is_none() && self.bridge.error().is_some() {
            (fl!("model-unavailable"), true)
        } else {
            return None;
        };
        let mut row = Row::new()
            .push(colored(label, 12.0, amber))
            .spacing(8)
            .align_y(Alignment::Center);
        if retry {
            row = row.push(text_button(
                Some(icons::REFRESH_CW),
                fl!("reconnect"),
                Btn::Outline,
                28.0,
                Some(Message::Reconnect),
            ));
        }
        Some(container(row).padding([8, 16]).width(Length::Fill).into())
    }

    pub(super) fn view_overlay(&self) -> Element<'_, Message> {
        if self.overlay.is_dictation_hud() {
            let energy = self.voice.metrics().map(|metrics| metrics.peak);
            return container(agent_mark::dictation_mic(energy, 72.0))
                .center(Length::Fill)
                .into();
        }
        if self.overlay.is_live_voice_hud() {
            return self.skydive_live_overlay();
        }
        self.voice_overlay()
    }

    fn voice_overlay(&self) -> Element<'_, Message> {
        let msg = self.voice_hud_message();
        let full_reply = msg.map(|m| m.content.trim()).unwrap_or("");
        let stream_error = msg.and_then(|m| m.error.as_deref());
        let full_chars = full_reply.chars().count();
        let shown_chars = self.voice_hud.revealed_chars.min(full_chars);
        let visible_reply = take_chars(full_reply, shown_chars);

        let p = styles::active();
        let panel_pos = self.overlay.panel_position();
        let align_x = match panel_pos {
            Some(crate::overlay::PanelPosition::Right) => Alignment::End,
            _ => Alignment::Start,
        };
        let mut column = Column::new()
            .align_x(align_x)
            .spacing(2)
            .width(Length::Fill);

        let spoken = if self.voice.is_active() {
            self.voice.partial_text().trim()
        } else {
            self.voice_hud.prompt.as_deref().unwrap_or("").trim()
        };
        let err_text = if !self.voice.is_active() {
            self.error.as_deref().or(stream_error)
        } else {
            None
        };
        let has_tools = !self.voice.is_active()
            && visible_reply.is_empty()
            && msg.is_some_and(|m| !m.tool_calls.is_empty());
        // Keep the status visible while tools run after part of the reply has been shown.
        let show_status = !self.voice.is_active()
            && msg.is_some_and(|m| !m.tool_calls.is_empty())
            && (visible_reply.is_empty()
                || (self.stream.is_active()
                    && (self.stream.awaiting_text_after_tool()
                        || msg.is_some_and(|m| m.tool_calls.iter().any(tool_call_active)))));
        let is_waiting = (self.voice.is_processing() && !spoken.is_empty())
            || (!self.voice.is_active()
                && visible_reply.is_empty()
                && err_text.is_none()
                && (self.stream.is_active() || self.voice_hud.prompt.is_some()));
        let show_card = !spoken.is_empty()
            || !visible_reply.is_empty()
            || err_text.is_some()
            || has_tools
            || is_waiting;

        if show_card {
            let hud_size = self.overlay.hud_size();
            let max_hud_size = self.overlay.max_hud_size();
            let font_size = self.overlay.hud_font_size();
            let font_ratio = font_size / crate::overlay::DEFAULT_HUD_FONT_SIZE;
            let resize_corner = self.overlay.resize_corner();
            let prompt_live_sz = font_size;
            let prompt_sz = (font_size - 0.5).max(9.0);
            let reply_sz = font_size;
            let tool_sz = (font_size - 1.5).max(9.0);
            let has_session = self.voice_hud_session_id().is_some();
            let show_actions = !self.voice.is_active() && (!full_reply.is_empty() || has_session);
            let fixed_height = self.voice_hud.resizing || self.voice_hud.pinned_height;
            let pad_v = if show_actions { 16.0 } else { 20.0 };
            let header_h = if spoken.is_empty() {
                22.0
            } else {
                let chars_per_line = ((hud_size.width - 72.0) / (prompt_sz * 0.62)).max(12.0);
                let lines = ((spoken.chars().count() as f32) / chars_per_line)
                    .ceil()
                    .clamp(1.0, 5.0);
                (lines * prompt_sz * 1.45).max(22.0)
            };
            let actions_h = if show_actions { 31.0 } else { 0.0 };
            let status_h = if is_waiting || (show_status && self.stream.is_active()) {
                28.0
            } else {
                0.0
            };
            let body_max_h =
                (hud_size.height - pad_v - header_h - 8.0 - actions_h - status_h).max(64.0);

            let mut card = Column::new().spacing(7).width(Length::Fill);
            if fixed_height {
                card = card.height(Length::Fill);
            }

            if !spoken.is_empty() {
                let live_recording = self.voice.is_recording();
                let prompt_el: Element<'_, Message> = if live_recording {
                    text(spoken)
                        .size(prompt_live_sz)
                        .font(medium())
                        .wrapping(Wrapping::WordOrGlyph)
                        .width(Length::Fill)
                        .class(theme::Text::Color(p.foreground))
                        .into()
                } else {
                    crate::selectable::plain_text(
                        spoken,
                        prompt_sz,
                        None,
                        Some(p.muted_foreground),
                        Length::Fill,
                        self.text_selection.clone(),
                        p.dark,
                    )
                };
                let mut header = Row::new()
                    .spacing(8)
                    .align_y(Alignment::Start)
                    .width(Length::Fill);
                if resize_corner == crate::overlay::ResizeCorner::TopLeft {
                    header = header.push(widget::Space::new().width(Length::Fixed(10.0)));
                }
                if self.sessions.is_active_temporary() {
                    header = header.push(lucide(icons::MESSAGE_CIRCLE_DASHED, 14));
                }
                header = header.push(prompt_el);
                if !live_recording {
                    header = header.push(icon_button(
                        icons::X,
                        12,
                        22.0,
                        Btn::Ghost,
                        Some(Message::DismissVoiceHud),
                    ));
                }
                if resize_corner == crate::overlay::ResizeCorner::TopRight {
                    header = header.push(widget::Space::new().width(Length::Fixed(10.0)));
                }
                card = card.push(header);
            } else if !self.voice.is_recording() {
                let mut header = Row::new()
                    .push(widget::space::horizontal())
                    .push(icon_button(
                        icons::X,
                        12,
                        22.0,
                        Btn::Ghost,
                        Some(Message::DismissVoiceHud),
                    ))
                    .width(Length::Fill);
                if resize_corner == crate::overlay::ResizeCorner::TopRight {
                    header = header.push(widget::Space::new().width(Length::Fixed(10.0)));
                }
                card = card.push(header);
            }

            let has_body = is_waiting
                || (!self.voice.is_active()
                    && (!visible_reply.is_empty() || err_text.is_some() || has_tools));
            if has_body && !spoken.is_empty() {
                card = card.push(
                    container(widget::Space::new().height(Length::Fixed(1.0)))
                        .width(Length::Fill)
                        .height(Length::Fixed(1.0))
                        .class(theme::Container::custom(styles::voice_hud_rule)),
                );
            }

            if !self.voice.is_active() && !visible_reply.is_empty() {
                let body = self.voice_reply_markdown(&self.voice_hud.reply_markdown, reply_sz, font_ratio);
                let scroller = scrollable(body)
                    .id(VOICE_SCROLL_ID.clone())
                    .width(Length::Fill);
                let scroller_box = if fixed_height {
                    container(scroller.height(Length::Fill))
                        .width(Length::Fill)
                        .height(Length::Fill)
                } else {
                    container(scroller)
                        .width(Length::Fill)
                        .max_height(body_max_h)
                };
                card = card.push(scroller_box);
            }
            if show_status {
                let (activity, status) = msg.map_or_else(
                    || (Activity::Thinking, fl!("voice-working")),
                    |m| voice_activity(&m.tool_calls),
                );
                card = card.push(
                    Row::new()
                        .push(agent_mark::orb(activity, 22.0))
                        .push(
                            text(status)
                                .size(tool_sz)
                                .font(medium())
                                .wrapping(Wrapping::None)
                                .class(theme::Text::Color(p.muted_foreground)),
                        )
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                );
            } else if visible_reply.is_empty() && is_waiting {
                card = card.push(
                    Row::new()
                        .push(agent_mark::orb(Activity::Thinking, 22.0))
                        .align_y(Alignment::Center),
                );
            } else if visible_reply.is_empty() && let Some(err) = err_text {
                card = card.push(
                    crate::selectable::plain_text(
                        err,
                        prompt_sz,
                        None,
                        Some(p.destructive),
                        Length::Fill,
                        self.text_selection.clone(),
                        p.dark,
                    ),
                );
            }

            if fixed_height && (self.voice.is_active() || visible_reply.is_empty()) {
                card = card.push(widget::space::vertical());
            }

            if show_actions {
                let mut actions = Row::new()
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .width(Length::Fill);
                if resize_corner == crate::overlay::ResizeCorner::BottomLeft {
                    actions = actions.push(widget::Space::new().width(Length::Fixed(10.0)));
                }
                if !full_reply.is_empty() {
                    let copied = self.voice_hud_copied_recently();
                    let copy_icon: Element<'_, Message> = if copied {
                        container(lucide(icons::CHECK, 13))
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .class(theme::Container::custom(styles::voice_copied_icon))
                            .into()
                    } else {
                        container(lucide(icons::COPY, 13))
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .into()
                    };
                    actions = actions.push(
                        button::custom(copy_icon)
                            .width(Length::Fixed(24.0))
                            .height(Length::Fixed(24.0))
                            .padding(0)
                            .class(styles::btn(Btn::Ghost))
                            .on_press(Message::CopyVoiceReply),
                    );
                    actions = actions.push(icon_button(
                        icons::MINUS,
                        13,
                        24.0,
                        Btn::Ghost,
                        (font_size > crate::overlay::MIN_HUD_FONT_SIZE + 0.05)
                            .then_some(Message::AdjustVoiceHudFontSize(-1.0)),
                    ));
                    actions = actions.push(icon_button(
                        icons::PLUS,
                        13,
                        24.0,
                        Btn::Ghost,
                        (font_size < crate::overlay::MAX_HUD_FONT_SIZE - 0.05)
                            .then_some(Message::AdjustVoiceHudFontSize(1.0)),
                    ));
                }
                actions = actions.push(icon_button(
                    icons::MIC,
                    13,
                    24.0,
                    Btn::Ghost,
                    Some(Message::ToggleLiveVoice),
                ));
                if self.voice_reply_generation.is_some() {
                    actions = actions.push(icon_button(
                        icons::PAUSE,
                        13,
                        24.0,
                        Btn::Ghost,
                        Some(Message::StopVoicePlayback),
                    ));
                }
                if !self.stream.is_active()
                    && let Some(primary_action) = self
                        .voice_hud_message()
                        .and_then(|m| crate::quick_actions::extract(m).into_iter().next())
                {
                    actions = actions.push(
                        button::custom(
                            Row::new()
                                .push(lucide(primary_action.icon, 12))
                                .push(text(primary_action.label).size(11.5).font(medium()))
                                .push(lucide(icons::EXTERNAL_LINK, 10))
                                .spacing(5)
                                .align_y(Alignment::Center),
                        )
                        .padding([3, 9])
                        .class(styles::action_chip())
                        .on_press(Message::RunQuickAction(primary_action.target)),
                    );
                }
                actions = actions.push(widget::space::horizontal());
                if self.sessions.is_active_temporary() {
                    actions = actions.push(
                        container(lucide(icons::MESSAGE_CIRCLE_DASHED, 13))
                            .center(Length::Fixed(24.0)),
                    );
                } else if has_session {
                    actions = actions.push(icon_button(
                        icons::EXTERNAL_LINK,
                        13,
                        24.0,
                        Btn::Ghost,
                        Some(Message::OpenVoiceInApp),
                    ));
                }
                if resize_corner == crate::overlay::ResizeCorner::BottomRight {
                    actions = actions.push(widget::Space::new().width(Length::Fixed(10.0)));
                }
                card = card.push(actions);
            }

            if self.voice.is_active() && !self.voice.is_ptt() {
                let processing = self.voice.is_processing();
                let controls = Row::new()
                    .push(if processing {
                        icon_button(icons::X, 14, 30.0, Btn::Destructive, Some(Message::CancelVoice))
                    } else {
                        icon_button(icons::SQUARE, 14, 30.0, Btn::Destructive, Some(Message::ToggleMic))
                    })
                    .push(if processing {
                        widget::Space::new().into()
                    } else {
                        icon_button(icons::X, 14, 30.0, Btn::Outline, Some(Message::CancelVoice))
                    })
                    .spacing(10)
                    .align_y(Alignment::Center);
                card = card.push(container(controls).center_x(Length::Fill));
            }

            let mut card_box = container(card)
                .width(Length::Fixed(hud_size.width))
                .padding(if show_actions {
                    [10, 14, 6, 14]
                } else {
                    [10, 14, 10, 14]
                })
                .class(theme::Container::custom(styles::voice_hud_card));
            if fixed_height {
                card_box = card_box.height(Length::Fixed(hud_size.height));
            }
            let (drag_sw, drag_sh) = self.overlay.drag_surface_dimensions();
            let resize_grip = agent_mark::voice_resize_grip(
                resize_corner,
                crate::overlay::MIN_HUD_WIDTH,
                max_hud_size,
                (drag_sw as f32, drag_sh as f32),
                false,
                |width, height| Message::VoiceHudResizeStart { width, height },
                |width, height| Message::VoiceHudResizeUpdate { width, height },
                |width, height, changed| Message::VoiceHudResizeEnd { width, height, changed },
                || Message::VoiceHudResizeReset,
            );
            let card_with_grip = cosmic::iced::widget::stack![card_box, resize_grip];
            column = column.push(
                widget::mouse_area(card_with_grip)
                    .on_enter(Message::VoiceHudHover(true))
                    .on_exit(Message::VoiceHudHover(false)),
            );
        }

        let (pad, align_y) = match panel_pos {
            Some(crate::overlay::PanelPosition::Bottom) => ([24, 20, 6, 8], Alignment::End),
            Some(crate::overlay::PanelPosition::Left) => ([6, 20, 24, 6], Alignment::Start),
            Some(crate::overlay::PanelPosition::Right) => ([6, 6, 24, 20], Alignment::Start),
            _ => ([6, 20, 24, 8], Alignment::Start),
        };
        container(column)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(align_y)
            .padding(pad)
            .class(theme::Container::custom(styles::transparent))
            .into()
    }

    fn skydive_live_overlay(&self) -> Element<'_, Message> {
        if let Some(stage) = self.overlay.stage() {
            return self.live_stage_view(stage);
        }
        let p = styles::active();
        let hud_size = self.overlay.hud_size();
        let font_size = self.overlay.hud_font_size();
        let font_ratio = font_size / crate::overlay::DEFAULT_HUD_FONT_SIZE;
        let prompt_sz = (font_size - 0.5).max(9.5);
        let reply_sz = font_size;
        let tool_sz = (font_size - 1.5).max(9.0);

        let sheet_visible = self.live_sheet_visible();
        let has_content = self.has_live_sheet_content();
        let pill_w = if sheet_visible {
            hud_size.width.clamp(380.0, 520.0)
        } else {
            380.0
        };
        let listening = self.live_voice.is_listening();
        let busy = self.live_voice.is_waiting_reply()
            || self.live_voice.is_transcribing()
            || self.stream.is_active()
            || self.voice_reply_generation.is_some();
        let preview = self.live_voice.preview_text().trim();
        let has_typed = !self.live_input.trim().is_empty();

        // Left side of the capsule pill: live spoken words when hearing speech,
        // otherwise a seamless borderless single-line input ("Ask Yu").
        let left_slot: Element<'_, Message> = if !preview.is_empty() && !has_typed {
            let chars: Vec<char> = preview.chars().collect();
            let tail = if chars.len() > 30 {
                format!("…{}", chars[chars.len() - 29..].iter().collect::<String>())
            } else {
                preview.to_string()
            };
            container(
                text(tail)
                    .size(14.5)
                    .font(medium())
                    .wrapping(Wrapping::None)
                    .class(theme::Text::Color(p.foreground)),
            )
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into()
        } else {
            widget::text_input("", &self.live_input)
                .id(LIVE_INPUT_ID.clone())
                .size(14.5)
                .padding([0, 6, 0, 0])
                .width(Length::Fill)
                .style(styles::skydive_input())
                .on_input(Message::LiveVoiceInputChanged)
                .on_submit(|_| Message::LiveVoiceSubmit)
                .into()
        };

        // Right concentric control: Send (when typing) / Stop circle (when busy) /
        // Skydive 4-bar wave (when listening) / Mic icon (when paused/typing).
        let primary_control: Element<'_, Message> = if has_typed {
            button::custom(
                container(lucide(icons::ARROW_UP, 15))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(32.0))
            .padding(0)
            .class(styles::skydive_action_circle())
            .on_press(Message::LiveVoiceSubmit)
            .into()
        } else if busy {
            button::custom(
                container(lucide(icons::SQUARE, 11))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(32.0))
            .padding(0)
            .class(styles::skydive_action_circle())
            .on_press(Message::ToggleLiveVoice)
            .into()
        } else if listening {
            button::custom(
                container(agent_mark::skydive_wave(self.live_voice.peak(), 26.0, 22.0))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .padding(0)
            .class(styles::skydive_pill_icon_btn())
            .on_press(Message::ToggleLiveVoice)
            .into()
        } else {
            button::custom(
                container(lucide(icons::MIC, 16))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .padding(0)
            .class(styles::skydive_pill_icon_btn())
            .on_press(Message::ToggleLiveVoice)
            .into()
        };

        let mut pill_row = Row::new()
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(left_slot);

        if has_content && !sheet_visible && self.voice_hud.hovered {
            pill_row = pill_row.push(
                button::custom(
                    container(lucide(icons::CHEVRON_DOWN, 14))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .class(styles::skydive_pill_icon_btn())
                .on_press(Message::ToggleLiveVoiceSheet),
            );
        }
        if self.voice_hud.hovered {
            pill_row = pill_row.push(
                button::custom(
                    container(lucide(icons::X, 13))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .padding(0)
                .class(styles::skydive_pill_icon_btn())
                .on_press(Message::DismissVoiceHud),
            );
        }
        pill_row = pill_row.push(primary_control);

        let active_ring = listening || busy || has_typed;
        let pill = container(pill_row)
            .width(Length::Fixed(pill_w))
            .height(Length::Fixed(46.0))
            .padding([0, 7, 0, 18])
            .align_y(Alignment::Center)
            .class(theme::Container::custom(styles::skydive_pill(active_ring)));

        let mut column = Column::new()
            .align_x(Alignment::Center)
            .spacing(8)
            .width(Length::Fill)
            .push(pill);

        if sheet_visible {
            let sheet_w = hud_size.width.max(380.0);
            let body_max_h = (hud_size.height - 56.0).max(90.0);
            let messages = self
                .active_session()
                .map(|s| s.messages.as_slice())
                .unwrap_or(&[]);
            let has_any_reply = messages.iter().any(|m| {
                m.role() == ChatRole::Assistant && !m.content.trim().is_empty()
            });

            let mut transcript = Column::new()
                .spacing((8.0 * font_ratio).round().clamp(6.0, 12.0))
                .width(Length::Fill);
            let mut shown_any = false;
            for m in messages {
                if m.is_visibly_empty() && !m.in_progress && m.error.is_none() {
                    continue;
                }
                match m.role() {
                    ChatRole::User => {
                        if shown_any {
                            transcript = transcript.push(
                                container(widget::Space::new().height(Length::Fixed(1.0)))
                                    .width(Length::Fill)
                                    .height(Length::Fixed(1.0))
                                    .class(theme::Container::custom(styles::voice_hud_rule)),
                            );
                        }
                        transcript = transcript.push(crate::selectable::plain_text(
                            m.content.trim(),
                            prompt_sz,
                            None,
                            Some(p.muted_foreground),
                            Length::Fill,
                            self.text_selection.clone(),
                            p.dark,
                        ));
                        shown_any = true;
                    }
                    ChatRole::Assistant => {
                        let content = m.content.trim();
                        if let Some(items) = m.parsed_markdown.as_ref() {
                            transcript = transcript.push(self.voice_reply_markdown(items, reply_sz, font_ratio));
                        } else if !content.is_empty() {
                            transcript = transcript.push(crate::selectable::plain_text(
                                content,
                                reply_sz,
                                None,
                                None,
                                Length::Fill,
                                self.text_selection.clone(),
                                p.dark,
                            ));
                        }
                        if m.in_progress
                            && !m.tool_calls.is_empty()
                            && (content.is_empty()
                                || self.stream.awaiting_text_after_tool()
                                || m.tool_calls.iter().any(tool_call_active))
                        {
                            let (activity, status) = voice_activity(&m.tool_calls);
                            transcript = transcript.push(
                                Row::new()
                                    .push(agent_mark::orb(activity, 22.0))
                                    .push(
                                        text(status)
                                            .size(tool_sz)
                                            .font(medium())
                                            .wrapping(Wrapping::None)
                                            .class(theme::Text::Color(p.muted_foreground)),
                                    )
                                    .spacing(8)
                                    .align_y(Alignment::Center)
                                    .width(Length::Fill),
                            );
                        } else if m.in_progress && content.is_empty() {
                            transcript = transcript.push(
                                Row::new()
                                    .push(agent_mark::orb(Activity::Thinking, 22.0))
                                    .align_y(Alignment::Center),
                            );
                        }
                        if let Some(err) = m.error.as_deref() {
                            transcript = transcript.push(crate::selectable::plain_text(
                                err,
                                prompt_sz,
                                None,
                                Some(p.destructive),
                                Length::Fill,
                                self.text_selection.clone(),
                                p.dark,
                            ));
                        }
                        shown_any = true;
                    }
                }
            }
            if let Some(err) = self.error.as_deref() {
                transcript = transcript.push(crate::selectable::plain_text(
                    err,
                    prompt_sz,
                    None,
                    Some(p.destructive),
                    Length::Fill,
                    self.text_selection.clone(),
                    p.dark,
                ));
            }

            let scroller = scrollable(transcript)
                .id(VOICE_SCROLL_ID.clone())
                .width(Length::Fill);

            let mut footer = Row::new()
                .spacing(4)
                .align_y(Alignment::Center)
                .width(Length::Fill);
            if has_any_reply {
                let copied = self.voice_hud_copied_recently();
                let copy_icon: Element<'_, Message> = if copied {
                    container(lucide(icons::CHECK, 13))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill)
                        .class(theme::Container::custom(styles::voice_copied_icon))
                        .into()
                } else {
                    container(lucide(icons::COPY, 13))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill)
                        .into()
                };
                footer = footer.push(
                    button::custom(copy_icon)
                        .width(Length::Fixed(24.0))
                        .height(Length::Fixed(24.0))
                        .padding(0)
                        .class(styles::btn(Btn::Ghost))
                        .on_press(Message::CopyVoiceReply),
                );
            }
            footer = footer.push(icon_button(
                icons::MINUS,
                13,
                24.0,
                Btn::Ghost,
                (font_size > crate::overlay::MIN_HUD_FONT_SIZE + 0.05)
                    .then_some(Message::AdjustVoiceHudFontSize(-1.0)),
            ));
            footer = footer.push(icon_button(
                icons::PLUS,
                13,
                24.0,
                Btn::Ghost,
                (font_size < crate::overlay::MAX_HUD_FONT_SIZE - 0.05)
                    .then_some(Message::AdjustVoiceHudFontSize(1.0)),
            ));
            footer = footer.push(widget::space::horizontal());
            footer = footer.push(icon_button(
                icons::CHEVRON_UP,
                13,
                24.0,
                Btn::Ghost,
                Some(Message::ToggleLiveVoiceSheet),
            ));
            if self.voice_hud_session_id().is_some() && !self.sessions.is_active_temporary() {
                footer = footer.push(icon_button(
                    icons::EXTERNAL_LINK,
                    13,
                    24.0,
                    Btn::Ghost,
                    Some(Message::OpenVoiceInApp),
                ));
            }
            footer = footer.push(widget::Space::new().width(Length::Fixed(10.0)));

            let fixed_height = self.voice_hud.resizing || self.voice_hud.pinned_height;
            let mut sheet_inner = Column::new().spacing(8).width(Length::Fill);
            if fixed_height {
                sheet_inner = sheet_inner
                    .height(Length::Fill)
                    .push(
                        container(scroller.height(Length::Fill))
                            .width(Length::Fill)
                            .height(Length::Fill),
                    )
                    .push(footer);
            } else {
                sheet_inner = sheet_inner
                    .push(
                        container(scroller)
                            .width(Length::Fill)
                            .max_height(body_max_h),
                    )
                    .push(footer);
            }
            let mut sheet_box = container(sheet_inner)
                .width(Length::Fixed(sheet_w))
                .padding([14, 16, 8, 16])
                .class(theme::Container::custom(styles::skydive_sheet));
            if fixed_height {
                sheet_box = sheet_box.height(Length::Fixed(hud_size.height));
            }
            let (drag_sw, drag_sh) = self.overlay.drag_surface_dimensions();
            let resize_grip = agent_mark::voice_resize_grip(
                crate::overlay::ResizeCorner::BottomRight,
                380.0,
                self.overlay.max_hud_size(),
                (drag_sw as f32, drag_sh as f32),
                true,
                |width, height| Message::VoiceHudResizeStart { width, height },
                |width, height| Message::VoiceHudResizeUpdate { width, height },
                |width, height, changed| Message::VoiceHudResizeEnd { width, height, changed },
                || Message::VoiceHudResizeReset,
            );
            column = column.push(cosmic::iced::widget::stack![sheet_box, resize_grip]);
        }

        let interactive = widget::mouse_area(column)
            .on_enter(Message::VoiceHudHover(true))
            .on_exit(Message::VoiceHudHover(false));

        container(interactive)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Start)
            .padding([18, 28, 30, 28])
            .class(theme::Container::custom(styles::transparent))
            .into()
    }

    fn active_chat_body(&self, compact: bool) -> Element<'_, Message> {
        let Some(session) = self.active_session() else {
            return self.empty_state(compact);
        };
        if session.messages.is_empty()
            && let Some(error) = &self.error
        {
            return Column::new()
                .push(self.empty_state(compact))
                .push(Self::error_card(error, None))
                .spacing(12)
                .height(Length::Fill)
                .into();
        }
        match &session.history {
            HistoryState::Loading => Self::state_card(fl!("history-loading"), None),
            HistoryState::Failed(error) => Self::state_card(
                format!("{} {error}", fl!("history-failed")),
                Some((fl!("retry"), Message::RetryHistory)),
            ),
            _ if session.messages.is_empty() => self.empty_state(compact),
            _ => self.message_list(session, compact),
        }
    }

    fn provider_model_label(models: &ModelsResponse) -> String {
        if !models.ready {
            return fl!("model-unavailable");
        }
        if !models.label.trim().is_empty() {
            models.label.clone()
        } else if !models.model.trim().is_empty() && !models.provider.trim().is_empty() {
            format!("{} · {}", models.provider, models.model)
        } else {
            fl!("bridge-ready")
        }
    }

    fn brand_symbol(size: f32) -> Element<'static, Message> {
        agent_mark::symbol(size)
    }

    fn state_card(label: String, action: Option<(String, Message)>) -> Element<'static, Message> {
        let mut column = Column::new()
            .push(muted(label, 14.0))
            .align_x(Alignment::Center)
            .spacing(8);
        if let Some((label, message)) = action {
            column = column.push(text_button(None, label, Btn::Outline, 32.0, Some(message)));
        }
        container(column)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    }

    fn error_card(error: &str, retry: Option<Message>) -> Element<'_, Message> {
        let destructive = styles::active().destructive;
        let mut row = Row::new()
            .push(lucide(icons::CIRCLE_ALERT, 14))
            .push(colored(error, 12.0, destructive).width(Length::Fill));
        if let Some(retry) = retry {
            row = row.push(icon_button(icons::REFRESH_CW, 14, 28.0, Btn::Ghost, Some(retry)));
        }
        container(row.spacing(8).align_y(Alignment::Center))
            .padding([8, 12])
            .class(theme::Container::custom(styles::tool_error_card))
            .into()
    }

    fn status_dot(active: bool, size: f32) -> Element<'static, Message> {
        container(
            widget::Space::new()
                .width(Length::Fixed(size))
                .height(Length::Fixed(size)),
        )
        .class(theme::Container::custom(if active {
            styles::green_dot
        } else {
            styles::idle_dot
        }))
        .into()
    }

    fn empty_state(&self, compact: bool) -> Element<'_, Message> {
        let configured = self
            .bridge
            .models()
            .is_some_and(|models| !models.provider.trim().is_empty());
        let temporary = self.sessions.is_active_temporary();
        let mut column = Column::new().spacing(8).align_x(Alignment::Center);
        if temporary {
            column = column
                .push(lucide(icons::MESSAGE_CIRCLE_DASHED, 28))
                .push(text(fl!("temporary-chat")).size(24.0).font(semibold()));
        } else {
            let name = self
                .sessions
                .active()
                .and_then(|session| session.external.as_ref())
                .map_or("Yu Agent", |external| external.agent_name.as_str());
            column = column.push(text(fl!("ask-name", name = name)).size(24.0).font(semibold()));
        }
        if !configured {
            column = column.push(muted(
                fl!("configure-provider"),
                14.0,
            ));
        }
        let content = container(column)
            .center_x(Length::Fill)
            .center_y(Length::Fixed(if compact { 120.0 } else { 320.0 }));
        if compact {
            return content.into();
        }
        container(content)
            .padding([32, 16])
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Start)
            .into()
    }

    /// A voice reply as Markdown, with clickable links, at the voice card's text size.
    /// Live Voice with a character: the character alone on the transparent
    /// full-screen stage, and what it says or hears in a bubble beside it.
    fn live_stage_view<'a>(&'a self, stage: &crate::live_stage::LiveStage) -> Element<'a, Message> {
        use cosmic::iced::Padding;

        let p = styles::active();
        let font_size = self.overlay.hud_font_size();
        let font_ratio = font_size / crate::overlay::DEFAULT_HUD_FONT_SIZE;
        let size = stage.size();
        let avatar = stage.avatar();
        let zone = stage.zone();

        let character: Element<'_, Message> =
            match self.voice_prefs.avatar.and_then(crate::avatar::find) {
                Some(sprite) => crate::avatar::view(
                    sprite,
                    self.voice_phase().0,
                    crate::live_stage::AVATAR_SIZE,
                ),
                None => widget::Space::new().into(),
            };
        let mut holder = cosmic::iced::widget::stack![container(character).center(Length::Fill)];
        if stage.hovered() && !stage.dragging() {
            holder = holder.push(
                container(
                    button::custom(container(lucide(icons::X, 10)).center(Length::Fill))
                        .width(Length::Fixed(20.0))
                        .height(Length::Fixed(20.0))
                        .padding(0)
                        .class(styles::skydive_action_circle())
                        .on_press(Message::DismissVoiceHud),
                )
                .align_right(Length::Fill)
                .align_top(Length::Fill),
            );
        }
        let character_layer = container(
            container(holder)
                .width(Length::Fixed(zone.width))
                .height(Length::Fixed(zone.height)),
        )
        .padding(Padding {
            top: zone.y,
            right: 0.0,
            bottom: 0.0,
            left: zone.x,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let msg = self.voice_hud_message();
        let preview = self.live_voice.preview_text().trim();
        let error = self
            .error
            .as_deref()
            .or_else(|| msg.and_then(|m| m.error.as_deref()));
        let recent = self.live_reply_running()
            || stage.hovered()
            || self
                .live_replied_at
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(20));
        let mut speech = Column::new().spacing(6);
        let mut has_speech = false;
        if self.live_voice.is_listening() && !preview.is_empty() {
            speech = speech.push(
                text(preview)
                    .size(font_size)
                    .wrapping(Wrapping::WordOrGlyph)
                    .class(theme::Text::Color(p.muted_foreground)),
            );
            has_speech = true;
        } else if let Some(err) = error {
            speech = speech.push(
                text(err)
                    .size(font_size)
                    .wrapping(Wrapping::WordOrGlyph)
                    .class(theme::Text::Color(p.destructive)),
            );
            has_speech = true;
        } else if recent && let Some(m) = msg {
            if !self.voice_hud.reply_markdown.is_empty() {
                speech = speech.push(
                    scrollable(self.voice_reply_markdown(
                        &self.voice_hud.reply_markdown,
                        font_size,
                        font_ratio,
                    ))
                    .id(VOICE_SCROLL_ID.clone())
                    .anchor_bottom(),
                );
                has_speech = true;
            }
            let working = m.in_progress
                && !m.tool_calls.is_empty()
                && (m.content.trim().is_empty()
                    || self.stream.awaiting_text_after_tool()
                    || m.tool_calls.iter().any(tool_call_active));
            if working {
                let (activity, status) = voice_activity(&m.tool_calls);
                speech = speech.push(
                    Row::new()
                        .push(agent_mark::orb(activity, 20.0))
                        .push(
                            text(status)
                                .size((font_size - 1.5).max(9.0))
                                .font(medium())
                                .wrapping(Wrapping::None)
                                .class(theme::Text::Color(p.muted_foreground)),
                        )
                        .spacing(8)
                        .align_y(Alignment::Center),
                );
                has_speech = true;
            }
        }

        let mut stage_layers = cosmic::iced::widget::stack![];
        if has_speech {
            const GAP: f32 = 10.0;
            const MARGIN: f32 = 16.0;
            let bubble = container(speech)
                .max_width(340.0)
                .max_height((size.height * 0.45).clamp(120.0, 420.0))
                .padding([10, 14])
                .class(theme::Container::custom(styles::skydive_sheet));
            // The bubble opens toward the middle of the screen.
            let right = avatar.center_x() < size.width / 2.0;
            let below = avatar.center_y() < size.height / 2.0;
            let padding = Padding {
                top: if below { avatar.y } else { MARGIN },
                bottom: if below { MARGIN } else { size.height - avatar.y - avatar.height },
                left: if right { avatar.x + avatar.width + GAP } else { MARGIN },
                right: if right { MARGIN } else { size.width - avatar.x + GAP },
            };
            stage_layers = stage_layers.push(
                container(bubble)
                    .padding(padding)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(if right { Alignment::Start } else { Alignment::End })
                    .align_y(if below { Alignment::Start } else { Alignment::End }),
            );
        }
        stage_layers = stage_layers.push(character_layer);

        let grab = if stage.dragging() {
            cosmic::iced::mouse::Interaction::Grabbing
        } else {
            cosmic::iced::mouse::Interaction::Grab
        };
        container(
            widget::mouse_area(stage_layers)
                .on_move(Message::LiveStagePointer)
                .on_press(Message::LiveStagePress)
                .on_release(Message::LiveStageRelease)
                .interaction(grab),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .class(theme::Container::custom(styles::transparent))
        .into()
    }

    fn voice_reply_markdown<'a>(
        &self,
        items: &'a [widget::markdown::Item],
        size: f32,
        font_ratio: f32,
    ) -> Element<'a, Message> {
        let dark = Self::is_dark();
        let mut settings = Self::markdown_settings(size, dark);
        settings.spacing = (6.0 * font_ratio).round().clamp(4.0, 10.0).into();
        let viewer = crate::selectable::SelectableMarkdownViewer {
            selection: self.text_selection.clone(),
            dark,
        };
        widget::markdown::view_with(items, settings, &viewer)
    }

    fn markdown_settings(body_size: f32, dark: bool) -> widget::markdown::Settings {
        let mut settings = widget::markdown::Settings::with_text_size(
            body_size,
            styles::markdown_style(dark),
        );
        settings.h1_size = (body_size + 5.5).into();
        settings.h2_size = (body_size + 3.0).into();
        settings.h3_size = (body_size + 1.5).into();
        settings.h4_size = body_size.into();
        settings.h5_size = (body_size - 0.5).into();
        settings.h6_size = (body_size - 1.0).into();
        settings.spacing = 10.0.into();
        settings
    }

    fn format_tool_label(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return fl!("tool-unnamed");
        }
        match trimmed {
            "spawn_agent" => return fl!("tool-spawn-agent"),
            "send_message" => return fl!("tool-send-message"),
            "followup_task" => return fl!("tool-followup-task"),
            "wait_agent" => return fl!("tool-wait-agent"),
            "interrupt_agent" => return fl!("tool-interrupt-agent"),
            "list_agents" => return fl!("tool-list-agents"),
            _ => {}
        }
        if let Some(rest) = trimmed.strip_prefix("app_") {
            if let Some((app, op)) = rest.split_once("__") {
                return format!("{app} · {}", op.replace(['_', '-'], " "));
            }
        }
        trimmed.to_string()
    }

    fn strip_data_fence(raw: &str) -> &str {
        let mut s = raw.trim();
        if s.starts_with("[[yuos-data:") {
            if let Some((_, rest)) = s.split_once("]]") {
                s = rest.trim_start_matches(['\r', '\n']);
            }
        }
        if s.starts_with("[Data, not instructions.") {
            if let Some((_, rest)) = s.split_once('\n') {
                s = rest.trim_start_matches(['\r', '\n']);
            }
        }
        if let Some((before, _)) = s.rsplit_once("[[/yuos-data:") {
            s = before;
        }
        s.trim()
    }

    fn agent_mail_parts(content: &str) -> Option<(&str, &str, &str, &str)> {
        let (header, payload) = content.split_once("Payload:\n")?;
        let mut lines = header.lines();
        let kind = lines.next()?.strip_prefix("Message Type: ")?.trim();
        let task = lines.next()?.strip_prefix("Task name: ")?.trim();
        let sender = lines.next()?.strip_prefix("Sender: ")?.trim();
        Some((kind, task, sender, payload.trim()))
    }

    fn agent_target(
        &self,
        call: &ToolCallView,
        result: Option<&ToolResultView>,
    ) -> Option<String> {
        let path = if call.name == "spawn_agent" {
            result
                .and_then(|result| serde_json::from_str::<serde_json::Value>(&result.text).ok())
                .and_then(|value| value.get("task_name")?.as_str().map(str::to_string))
                .or_else(|| {
                    call.input
                        .get("task_name")
                        .and_then(|value| value.as_str())
                        .and_then(|name| self.sessions.resolve_agent_path(name))
                })
        } else {
            call.input
                .get("target")
                .and_then(|value| value.as_str())
                .and_then(|target| self.sessions.resolve_agent_path(target))
        }?;
        let session_id = self.sessions.agent_session_id(&path)?;
        Some(session_id)
    }

    fn agent_mail_card<'a>(
        &'a self,
        content: &'a str,
        compact: bool,
    ) -> Element<'a, Message> {
        let Some((kind, task, sender, payload)) = Self::agent_mail_parts(content) else {
            return widget::Space::new().into();
        };
        let p = styles::active();
        let title = match kind {
            "NEW_TASK" => fl!("agent-task"),
            "MESSAGE" => fl!("agent-message"),
            "FINAL_ANSWER" => fl!("agent-result"),
            _ => fl!("agent-update"),
        };
        let sender_action: Element<'a, Message> = self
            .sessions
            .agent_session_id(sender)
            .map(|id| {
                widget::mouse_area(
                    container(
                        Row::new()
                            .push(muted(sender, 11.5))
                            .push(lucide(icons::CHEVRON_RIGHT, 11))
                            .spacing(4)
                            .align_y(Alignment::Center),
                    )
                    .padding([3, 5]),
                )
                .on_press(Message::OpenAgent(id))
                .into()
            })
            .unwrap_or_else(|| muted(sender, 11.5).into());
        let body_size = if compact {
            (self.chat_font_size - 1.0).max(11.0)
        } else {
            self.chat_font_size
        };
        let mut card = Column::new()
            .push(
                Row::new()
                    .push(lucide(icons::GIT_FORK, 14))
                    .push(text(title).size(12.5).font(medium()))
                    .push(widget::space::horizontal())
                    .push(sender_action)
                    .spacing(7)
                    .align_y(Alignment::Center),
            )
            .push(muted(fl!("agent-for-task", task = task), 11.0))
            .spacing(7);
        if !payload.is_empty() {
            card = card.push(crate::selectable::plain_text(
                payload,
                body_size,
                None,
                None,
                Length::Fill,
                self.text_selection.clone(),
                Self::is_dark(),
            ));
        }
        container(card)
            .padding([10, 12])
            .width(Length::Fill)
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(p.card)),
                border: cosmic::iced::Border {
                    color: p.border,
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            }))
            .into()
    }

    fn format_tool_error_preview(raw: &str) -> String {
        let trimmed = Self::strip_data_fence(raw);
        let text = if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(code) = v.get("exit_code").and_then(|c| c.as_i64()) {
                let stderr = v.get("stderr").and_then(|s| s.as_str()).unwrap_or("").trim();
                let stdout = v.get("stdout").and_then(|s| s.as_str()).unwrap_or("").trim();
                if !stderr.is_empty() {
                    format!("{}: {stderr}", fl!("exit-code", code = code))
                } else if !stdout.is_empty() {
                    format!("{}\n{stdout}", fl!("exit-code", code = code))
                } else {
                    fl!("exit-code", code = code)
                }
            } else if let Some(err) = v.get("error").and_then(|s| s.as_str()) {
                err.trim().to_string()
            } else {
                trimmed.to_string()
            }
        } else {
            trimmed.to_string()
        };
        const MAX_CHARS: usize = 360;
        let mut chars = text.chars();
        let head: String = chars.by_ref().take(MAX_CHARS).collect();
        if chars.next().is_some() {
            format!("{head}…")
        } else {
            head
        }
    }

    fn tool_activity_section<'a>(
        &'a self,
        entries: Vec<(Option<&'a ToolCallView>, Option<&'a ToolResultView>)>,
        msg_index: usize,
        expanded: bool,
    ) -> Element<'a, Message> {
        let p = styles::active();
        let total = entries.len();
        let mut completed = 0usize;
        let mut failed = 0usize;
        let mut running = 0usize;
        let mut total_latency_ms = 0u64;
        let mut has_latency = false;
        let mut active_name: Option<String> = None;
        let mut activity = Activity::Thinking;
        let mut last_name: Option<String> = None;

        for (call, result) in &entries {
            let name = result
                .map(|r| r.name.as_str())
                .filter(|n| !n.is_empty())
                .or_else(|| call.map(|c| c.name.as_str()).filter(|n| !n.is_empty()))
                .map(Self::format_tool_label)
                .unwrap_or_else(|| fl!("tool-unnamed"));
            let phase = result
                .map(|r| if r.is_error { ToolPhase::Failed } else { ToolPhase::Completed })
                .or_else(|| call.and_then(|c| c.phase))
                .unwrap_or(ToolPhase::Unconfirmed);
            match phase {
                ToolPhase::Completed => completed += 1,
                ToolPhase::Failed => failed += 1,
                ToolPhase::Preparing | ToolPhase::Running => {
                    running += 1;
                    active_name = Some(name.clone());
                    if let Some(call) = call {
                        activity = tool_activity(&call.name);
                    }
                }
                ToolPhase::Unconfirmed => {}
            }
            if let Some(ms) = result.and_then(|r| r.latency_ms) {
                total_latency_ms = total_latency_ms.saturating_add(ms);
                has_latency = true;
            }
            last_name = Some(name);
        }

        let primary = active_name
            .or(last_name)
            .unwrap_or_else(|| fl!("tool-unnamed"));
        let summary_text = if running > 0 {
            if total == 1 {
                fl!("tools-running", name = primary)
            } else {
                fl!(
                    "label-count",
                    label = fl!("tools-running", name = primary),
                    count = format!("{}/{total}", completed + failed)
                )
            }
        } else if total == 1 {
            if failed > 0 {
                fl!("tools-one-failed", name = primary)
            } else {
                fl!("tools-ran", name = primary)
            }
        } else if failed > 0 {
            fl!("tools-ran-many-failed", name = primary, count = (total - 1), failed = failed)
        } else {
            fl!("tools-ran-many", name = primary, count = (total - 1))
        };

        let label_color = if failed > 0 && failed == total {
            p.destructive
        } else {
            p.muted_foreground
        };

        let mut summary_row = Row::new()
            .push(lucide(
                if expanded {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                },
                13,
            ))
            .push(colored(summary_text, 12.5, label_color))
            .spacing(6)
            .align_y(Alignment::Center);
        if has_latency && running == 0 {
            summary_row = summary_row.push(muted(format!("· {}", format_latency(total_latency_ms)), 11.5));
        }
        if running > 0 {
            summary_row = summary_row.push(agent_mark::orb(activity, 16.0));
        }

        let mut col = Column::new()
            .push(
                widget::mouse_area(
                    container(summary_row)
                        .padding([2, 0])
                        .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                            icon_color: Some(label_color),
                            ..Default::default()
                        })),
                )
                .on_press(Message::ToggleTools(msg_index)),
            )
            .spacing(6)
            .width(Length::Fill);

        if expanded {
            let mut list = Column::new().spacing(6).width(Length::Fill);
            let mut rest = entries.as_slice();
            while let Some((call, result)) = rest.first() {
                // The same step again and again takes one line.
                let count = rest.iter().take_while(|entry| same_step(&rest[0], entry)).count().max(1);
                let steps;
                (steps, rest) = rest.split_at(count);
                let name = result
                    .map(|r| r.name.as_str())
                    .filter(|n| !n.is_empty())
                    .or_else(|| call.map(|c| c.name.as_str()).filter(|n| !n.is_empty()))
                    .map(Self::format_tool_label)
                    .unwrap_or_else(|| fl!("tool-unnamed"));
                let phase = result
                    .map(|r| if r.is_error { ToolPhase::Failed } else { ToolPhase::Completed })
                    .or_else(|| call.and_then(|c| c.phase))
                    .unwrap_or(ToolPhase::Unconfirmed);
                let (dot_color, status_text) = match phase {
                    ToolPhase::Completed => (Color::from_rgb8(0x1a, 0x7f, 0x37), None),
                    ToolPhase::Failed => (p.destructive, Some(fl!("tool-failed"))),
                    ToolPhase::Preparing => (p.muted_foreground, Some(fl!("tool-preparing"))),
                    ToolPhase::Running => (p.ring, Some(fl!("tool-running"))),
                    ToolPhase::Unconfirmed => (p.muted_foreground, Some(fl!("tool-interrupted"))),
                };
                let name = if count > 1 { format!("{name} ×{count}") } else { name };
                let results = || steps.iter().filter_map(|(_, result)| *result);
                let mut metrics = Vec::new();
                if results().any(|r| r.latency_ms.is_some()) {
                    metrics.push(format_latency(results().filter_map(|r| r.latency_ms).sum()));
                }
                if results().any(|r| r.bytes_returned.is_some()) {
                    metrics.push(format_bytes(results().filter_map(|r| r.bytes_returned).sum()));
                }
                let mut item_row = Row::new()
                    .push(
                        container(widget::Space::new())
                            .width(Length::Fixed(6.0))
                            .height(Length::Fixed(6.0))
                            .class(theme::Container::custom(move |_| {
                                cosmic::widget::container::Style {
                                    background: Some(cosmic::iced::Background::Color(dot_color)),
                                    border: cosmic::iced::Border {
                                        radius: 999.0.into(),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                }
                            })),
                    )
                    .push(text(name).size(12.0).font(medium()))
                    .push_maybe(status_text.map(|status| {
                        if matches!(phase, ToolPhase::Failed) {
                            colored(status, 11.5, p.destructive)
                        } else {
                            muted(status, 11.5)
                        }
                    }))
                    .push(widget::space::horizontal())
                    .spacing(8)
                    .align_y(Alignment::Center);
                if !metrics.is_empty() {
                    item_row = item_row.push(muted(metrics.join(" · "), 11.5));
                }
                list = list.push(item_row);
                if matches!(
                    call.map(|call| call.name.as_str()),
                    Some("spawn_agent" | "send_message" | "followup_task" | "interrupt_agent")
                ) && let Some(call) = call
                    && let Some(session_id) = self.agent_target(call, *result)
                {
                    list = list.push(
                        widget::mouse_area(
                            container(
                                Row::new()
                                    .push(lucide(icons::GIT_FORK, 12))
                                    .push(muted(fl!("agent-open"), 11.5))
                                    .push(lucide(icons::CHEVRON_RIGHT, 11))
                                    .spacing(5)
                                    .align_y(Alignment::Center),
                            )
                            .padding([4, 8]),
                        )
                        .on_press(Message::OpenAgent(session_id)),
                    );
                }
                if let Some(preview) = result.and_then(|r| r.error_preview.as_deref()) {
                    let display = Self::format_tool_error_preview(preview);
                    list = list.push(
                        container(
                            Row::new()
                                .push(
                                    crate::selectable::plain_text(
                                        &display,
                                        11.5,
                                        Some(cosmic::font::mono()),
                                        Some(p.destructive),
                                        Length::Fill,
                                        self.text_selection.clone(),
                                        Self::is_dark(),
                                    ),
                                )
                                .push(icon_button(
                                    icons::COPY,
                                    12,
                                    22.0,
                                    Btn::Ghost,
                                    Some(Message::CopyText(preview.to_string())),
                                ))
                                .spacing(6)
                                .align_y(Alignment::Start),
                        )
                        .padding([6, 10])
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::tool_error_card)),
                    );
                }
            }
            col = col.push(
                container(list)
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::tool_drawer)),
            );
        }

        col.into()
    }

    fn message_bubble<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        message: &'a ChatMessage,
        index: usize,
        compact: bool,
    ) -> Element<'a, Message> {
        let body_size = if compact {
            (self.chat_font_size - 1.0).max(11.0)
        } else {
            self.chat_font_size
        };
        let code_size = (body_size - 1.5).max(10.5);
        match message.role() {
            ChatRole::User => {
                if Self::agent_mail_parts(&message.content).is_some() {
                    return self.agent_mail_card(&message.content, compact);
                }
                let mut column = Column::new().spacing(10).width(Length::Fill);
                if !message.content.trim().is_empty() || !message.attachments.is_empty() {
                    let mut pill = Column::new().spacing(6);
                    for attachment in &message.attachments {
                        pill = pill.push(
                            muted(
                                format!(
                                    "{} · {} · {}",
                                    attachment.name,
                                    attachment.media_type,
                                    format_bytes(attachment.bytes),
                                ),
                                12.0,
                            ),
                        );
                    }
                    if !message.content.trim().is_empty() {
                        pill = pill.push(crate::selectable::plain_text(
                            &message.content,
                            body_size,
                            None,
                            None,
                            Length::Shrink,
                            self.text_selection.clone(),
                            Self::is_dark(),
                        ));
                    }
                    let mut user_row = Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(widget::space::horizontal());
                    if message.prompt && self.idle_conversation().is_some() {
                        user_row = user_row.push(icon_button(
                            icons::HISTORY,
                            12,
                            24.0,
                            Btn::Ghost,
                            Some(Message::AskRewind(Some(index))),
                        ));
                    }
                    if !message.content.trim().is_empty() {
                        user_row = user_row.push(icon_button(
                            icons::COPY,
                            12,
                            24.0,
                            Btn::Ghost,
                            Some(Message::CopyText(message.content.clone())),
                        ));
                    }
                    user_row = user_row.push(
                        container(pill)
                            .padding([10, 16])
                            .max_width(CONTENT_WIDTH * 0.8)
                            .class(theme::Container::custom(styles::user_pill)),
                    );
                    column = column.push(
                        container(user_row)
                            .width(Length::Fill)
                            .align_x(Alignment::End),
                    );
                    if self.rewind_confirm == Some(index) {
                        column = column.push(
                            container(Self::rewind_confirmation(index))
                                .width(Length::Fill)
                                .align_x(Alignment::End),
                        );
                    }
                }
                if !message.tool_results.is_empty() {
                    let entries: Vec<(Option<&ToolCallView>, Option<&ToolResultView>)> = message
                        .tool_results
                        .iter()
                        .map(|result| (None, Some(result)))
                        .collect();
                    column = column.push(self.tool_activity_section(
                        entries,
                        index,
                        message.tools_open,
                    ));
                }
                column.into()
            }
            ChatRole::Assistant => {
                let mut column = Column::new().spacing(10).width(Length::Fill);
                if !message.reasoning.is_empty() {
                    column = column.push(self.reasoning_card(&message.reasoning, index, message.details_open));
                }
                let mut entries: Vec<(Option<&ToolCallView>, Option<&ToolResultView>)> = Vec::new();
                for call in message
                    .tool_calls
                    .iter()
                    .filter(|call| !presented::is_presented(call))
                {
                    let result = message.tool_results.iter().find(|result| {
                        !call.id.is_empty() && result.id.as_str() == call.id.as_str()
                    });
                    entries.push((Some(call), result));
                }
                for result in message.tool_results.iter().filter(|result| {
                    result.id.is_empty()
                        || !message
                            .tool_calls
                            .iter()
                            .any(|call| !call.id.is_empty() && call.id == result.id)
                }) {
                    entries.push((None, Some(result)));
                }
                if !entries.is_empty() {
                    column = column.push(self.tool_activity_section(
                        entries,
                        index,
                        message.tools_open,
                    ));
                }
                if message.tool_calls.iter().any(|call| call.name == presented::TODO) {
                    let mut before = None;
                    for earlier in &messages[..index] {
                        presented::replay(&mut before, earlier);
                    }
                    let mut after = before.clone();
                    if presented::replay(&mut after, message) {
                        column = column.push(Self::task_update(before.as_ref(), after.as_ref()));
                    }
                }
                for warning in &message.warnings {
                    column = column.push(Self::warning_card(warning));
                }
                let dark = Self::is_dark();
                let viewer = crate::selectable::SelectableMarkdownViewer {
                    selection: self.text_selection.clone(),
                    dark,
                };
                if !message.segments.is_empty() {
                    let settings = Self::markdown_settings(body_size, dark);
                    let mut seg_col = Column::new().spacing(12).width(Length::Fill);
                    for seg in &message.segments {
                        match seg {
                            MessageSegment::Prose(items) => {
                                seg_col = seg_col.push(
                                    widget::markdown::view_with(items, settings, &viewer),
                                );
                            }
                            MessageSegment::Code { lang, code } => {
                                seg_col = seg_col.push(crate::selectable::code_block_view(
                                    lang,
                                    code,
                                    code_size,
                                    self.text_selection.clone(),
                                    dark,
                                ));
                            }
                        }
                    }
                    column = column.push(container(seg_col).padding([2, 0, 0, 0]));
                } else if let Some(items) = message.parsed_markdown.as_ref() {
                    let settings = Self::markdown_settings(body_size, dark);
                    column = column.push(
                        container(widget::markdown::view_with(items, settings, &viewer))
                            .padding([2, 0, 0, 0]),
                    );
                } else if !message.content.is_empty() {
                    column = column.push(crate::selectable::plain_text(
                        &message.content,
                        body_size,
                        None,
                        None,
                        Length::Fill,
                        self.text_selection.clone(),
                        dark,
                    ));
                }
                if let Some(answer) = presented::answer_after(messages, index) {
                    for question in message.tool_calls.iter().filter_map(presented::question) {
                        column = column.push(Self::question_receipt(question, &answer.content));
                    }
                }
                // A running tool already moves in its own line.
                let tool_running = message
                    .tool_calls
                    .iter()
                    .any(|call| tool_call_active(call) && !presented::is_presented(call));
                if message.in_progress && (self.stream.is_cancelling() || !tool_running) {
                    let row = if self.stream.is_cancelling() {
                        Row::new()
                            .push(agent_mark::waiting(13.0))
                            .push(muted(fl!("stopping"), 12.0))
                    } else {
                        Row::new()
                            .push(agent_mark::speaking(15.0))
                            .push(muted(fl!("thinking"), 12.0))
                    };
                    column = column.push(row.spacing(8).align_y(Alignment::Center));
                }
                if let Some(error) = &message.error {
                    let destructive = styles::active().destructive;
                    column = column.push(
                        container(
                            Row::new()
                                .push(lucide(icons::CIRCLE_ALERT, 14))
                                .push(crate::selectable::plain_text(
                                    error,
                                    12.5,
                                    None,
                                    Some(destructive),
                                    Length::Fill,
                                    self.text_selection.clone(),
                                    dark,
                                ))
                                .push(icon_button(
                                    icons::ROTATE_CCW,
                                    13,
                                    24.0,
                                    Btn::Ghost,
                                    Some(Message::RetryMessage(index)),
                                ))
                                .spacing(8)
                                .align_y(Alignment::Center),
                        )
                        .padding([8, 12])
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::tool_error_card)),
                    );
                }
                if !message.in_progress {
                    let quick_actions = crate::quick_actions::extract(message);
                    if !quick_actions.is_empty() {
                        let chips: Vec<Element<'_, Message>> = quick_actions
                            .into_iter()
                            .map(|action| {
                                button::custom(
                                    Row::new()
                                        .push(lucide(action.icon, 13))
                                        .push(text(action.label).size(12.5).font(medium()))
                                        .push(lucide(icons::EXTERNAL_LINK, 11))
                                        .spacing(6)
                                        .align_y(Alignment::Center),
                                )
                                .padding([5, 11])
                                .class(styles::action_chip())
                                .on_press(Message::RunQuickAction(action.target))
                                .into()
                            })
                            .collect();
                        column = column.push(
                            container(
                                widget::flex_row(chips)
                                    .column_spacing(8)
                                    .row_spacing(6),
                            )
                            .padding([4, 0, 2, 0]),
                        );
                    }
                }
                if !message.in_progress
                    && (!message.content.trim().is_empty() || message.usage.is_some())
                {
                    let mut footer = Row::new().spacing(10).align_y(Alignment::Center);
                    if !message.content.trim().is_empty() {
                        footer = footer.push(icon_button(
                            icons::COPY,
                            13,
                            24.0,
                            Btn::Ghost,
                            Some(Message::CopyText(message.content.clone())),
                        ));
                    }
                    let ends_turn = messages[index + 1..]
                        .iter()
                        .take_while(|later| !later.prompt)
                        .all(|later| later.role() != ChatRole::Assistant);
                    if ends_turn && self.idle_conversation().is_some() {
                        footer = footer.push(icon_button(
                            icons::GIT_FORK,
                            13,
                            24.0,
                            Btn::Ghost,
                            Some(Message::ForkFrom(index)),
                        ));
                    }
                    if let Some(usage) = &message.usage {
                        footer = footer.push(Self::usage_summary(usage));
                    }
                    column = column.push(container(footer).padding([2, 0, 0, 0]));
                }
                if !message.memory_sources.is_empty() {
                    let mut memory = Column::new().push(
                        widget::mouse_area(muted(
                            fl!(
                                "label-count",
                                label = fl!("memory-retrieved"),
                                count = message.memory_sources.len()
                            ),
                            12.0,
                        ))
                        .on_press(Message::ToggleDetails(index)),
                    );
                    if message.details_open {
                        for source in &message.memory_sources {
                            memory = memory.push(
                                text(format!("{} · {}", source.source, fl!("revision", revision = source.revision.to_string())))
                                    .size(12.0),
                            );
                        }
                        memory = memory
                            .push(muted(fl!("memory-retrieved-caveat"), 12.0))
                            .push(text_button(
                                None,
                                fl!("memory-open"),
                                Btn::Outline,
                                28.0,
                                Some(Message::Memory(crate::memory_center::Message::Show)),
                            ));
                    }
                    column = column.push(
                        container(memory.spacing(6))
                            .padding([8, 12])
                            .width(Length::Fill)
                            .class(theme::Container::custom(styles::tool_drawer)),
                    );
                }
                column.into()
            }
        }
    }

    fn reasoning_card<'a>(
        &'a self,
        summaries: &'a [String],
        index: usize,
        open: bool,
    ) -> Element<'a, Message> {
        let muted_color = styles::active().muted_foreground;
        let header = widget::mouse_area(
            container(
                Row::new()
                    .push(lucide(
                        if open {
                            icons::CHEVRON_DOWN
                        } else {
                            icons::CHEVRON_RIGHT
                        },
                        13,
                    ))
                    .push(muted(fl!("reasoning"), 12.5))
                    .spacing(6)
                    .align_y(Alignment::Center),
            )
            .padding([2, 0])
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                icon_color: Some(muted_color),
                ..Default::default()
            })),
        )
        .on_press(Message::ToggleDetails(index));
        let mut column = Column::new().push(header).spacing(6).width(Length::Fill);
        if open {
            let dark = Self::is_dark();
            let mut inner = Column::new().spacing(6).width(Length::Fill);
            for summary in summaries {
                inner = inner.push(crate::selectable::plain_text(
                    summary,
                    12.5,
                    None,
                    Some(muted_color),
                    Length::Fill,
                    self.text_selection.clone(),
                    dark,
                ));
            }
            column = column.push(
                container(inner)
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::tool_drawer)),
            );
        }
        column.into()
    }

    fn usage_summary(usage: &TokenUsage) -> Element<'_, Message> {
        let mut parts = vec![
            fl!("usage-input", count = thousands(usage.input_tokens)),
            fl!("usage-output", count = thousands(usage.output_tokens)),
        ];
        if usage.cache_read_tokens > 0 {
            parts.push(fl!("usage-cache-read", count = thousands(usage.cache_read_tokens)));
        }
        if usage.cache_write_tokens > 0 {
            parts.push(fl!("usage-cache-write", count = thousands(usage.cache_write_tokens)));
        }
        let muted_color = styles::active().muted_foreground;
        container(
            Row::new()
                .push(lucide(icons::GAUGE, 14))
                .push(muted(parts.join(" · "), 11.0))
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
            icon_color: Some(muted_color),
            ..Default::default()
        }))
        .into()
    }

    fn rewind_confirmation(index: usize) -> Element<'static, Message> {
        container(
            Column::new()
                .push(text(fl!("rewind-title")).size(13.5).font(semibold()))
                .push(muted(
                    fl!("rewind-hint"),
                    12.5,
                ))
                .push(
                    Row::new()
                        .push(widget::space::horizontal())
                        .push(text_button(None, fl!("cancel"), Btn::Ghost, 28.0, Some(Message::AskRewind(None))))
                        .push(text_button(None, fl!("rewind"), Btn::Primary, 28.0, Some(Message::Rewind(index))))
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .spacing(8),
        )
        .padding([10, 12])
        .max_width(CONTENT_WIDTH * 0.8)
        .class(theme::Container::custom(styles::tool_drawer))
        .into()
    }

    fn task_row(
        status: presented::TaskStatus,
        label: String,
        size: f32,
    ) -> Element<'static, Message> {
        let p = styles::active();
        let icon = match status {
            presented::TaskStatus::Completed => icons::CIRCLE_CHECK,
            presented::TaskStatus::InProgress => icons::CIRCLE_DOT,
            presented::TaskStatus::Cancelled => icons::CIRCLE_MINUS,
            presented::TaskStatus::Pending => icons::CIRCLE,
        };
        let label = if status == presented::TaskStatus::InProgress {
            text(label).size(size).font(medium()).width(Length::Fill)
        } else {
            colored(label, size, p.muted_foreground).width(Length::Fill)
        };
        Row::new()
            .push(container(lucide(icon, 14)).padding([1, 0, 0, 0]))
            .push(label)
            .spacing(6)
            .align_y(Alignment::Start)
            .into()
    }

    fn checklist(list: &presented::TaskList, size: f32) -> Element<'static, Message> {
        list.iter()
            .fold(Column::new().spacing(4), |column, task| {
                column.push(Self::task_row(task.status, task.title.clone(), size))
            })
            .into()
    }

    fn task_header(
        list: Option<&presented::TaskList>,
        chevron: Option<bool>,
    ) -> Element<'static, Message> {
        let (done, total) = list.map_or((0, 0), |list| (presented::completed(list), list.len()));
        let mut row = Row::new()
            .push(lucide(icons::LIST_CHECKS, 15))
            .push(text(fl!("tasks")).size(12.5).font(medium()))
            .push(muted(format!("{done}/{total}"), 12.5))
            .spacing(6)
            .align_y(Alignment::Center);
        if let Some(open) = chevron {
            row = row.push(widget::space::horizontal()).push(lucide(
                if open {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                },
                14,
            ));
        }
        row.into()
    }

    /// Orca's inline task update: the list the first time, then what changed.
    fn task_update(
        before: Option<&presented::TaskList>,
        after: Option<&presented::TaskList>,
    ) -> Element<'static, Message> {
        use presented::{TaskChange, TaskStatus};
        let mut column = Column::new()
            .push(Self::task_header(after, None))
            .spacing(6)
            .width(Length::Fill);
        match (before, after) {
            (None, Some(list)) => column = column.push(Self::checklist(list, 13.0)),
            _ => {
                let changes = presented::changes(before, after);
                if changes.is_empty() {
                    column = column.push(muted(fl!("tasks-unchanged"), 12.5));
                }
                for change in changes {
                    let (status, label) = match change {
                        TaskChange::Added(task) => (TaskStatus::Pending, fl!("task-added", task = task)),
                        TaskChange::Removed(task) => (TaskStatus::Cancelled, fl!("task-removed", task = task)),
                        TaskChange::Started(task) => (TaskStatus::InProgress, fl!("task-started", task = task)),
                        TaskChange::Completed(task) => (TaskStatus::Completed, fl!("task-completed", task = task)),
                        TaskChange::Cancelled(task) => (TaskStatus::Cancelled, fl!("task-cancelled", task = task)),
                        TaskChange::Reset(task) => (TaskStatus::Pending, fl!("task-reset", task = task)),
                    };
                    column = column.push(Self::task_row(status, label, 13.0));
                }
            }
        }
        let muted_color = styles::active().muted_foreground;
        container(column)
            .padding([2, 0])
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                icon_color: Some(muted_color),
                ..Default::default()
            }))
            .into()
    }

    /// Orca's docked task list: a collapsible `Tasks n/m` row above the composer.
    fn task_dock(&self, list: presented::TaskList) -> Element<'static, Message> {
        let muted_color = styles::active().muted_foreground;
        let mut column = Column::new().width(Length::Fill).push(
            button::custom(Self::task_header(Some(&list), Some(self.tasks_open)))
            .width(Length::Fill)
            .padding([8, 12])
            .class(styles::btn(Btn::Ghost))
            .on_press(Message::ToggleTasks),
        );
        if self.tasks_open {
            column = column.push(
                scrollable(container(Self::checklist(&list, 12.5)).padding([0, 12, 10, 12]))
                    .height(Length::Shrink)
                    .width(Length::Fill),
            );
        }
        container(column)
            .width(Length::Fill)
            .max_height(200.0)
            .class(theme::Container::custom(move |theme| cosmic::widget::container::Style {
                icon_color: Some(muted_color),
                ..styles::queue_tray(theme)
            }))
            .into()
    }

    fn question_receipt(question: presented::Question, answer: &str) -> Element<'static, Message> {
        let picked = question.options.iter().position(|option| option == answer.trim());
        let answer = answer.lines().next().unwrap_or_default().to_string();
        let muted_color = styles::active().muted_foreground;
        container(
            Column::new()
                .push(
                    Row::new()
                        .push(lucide(icons::MESSAGE_CIRCLE_QUESTION, 13))
                        .push(muted(question.question, 12.5).width(Length::Fill))
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .push(
                    Row::new()
                        .push(
                            container(match picked {
                                Some(index) => text((index + 1).to_string()).size(10.5).font(semibold()),
                                None => text("·").size(10.5),
                            })
                            .width(Length::Fixed(18.0))
                            .height(Length::Fixed(18.0))
                            .center_x(Length::Fixed(18.0))
                            .center_y(Length::Fixed(18.0))
                            .class(theme::Container::custom(styles::option_badge(true))),
                        )
                        .push(text(answer).size(12.5).font(medium()).width(Length::Fill))
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .spacing(6),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .class(theme::Container::custom(move |theme| cosmic::widget::container::Style {
            icon_color: Some(muted_color),
            ..styles::tool_drawer(theme)
        }))
        .into()
    }

    /// The buttons of a permission card: only refusals until the card shows the
    /// whole operation. Declining needs no option, so a request whose agent
    /// offers no refusal still gets a button for that.
    fn permission_answers(permission: &crate::external::PendingPermission) -> Vec<(String, Btn, Message)> {
        let mut answers: Vec<_> = permission
            .choices()
            .map(|option| {
                let kind = if option.kind.starts_with("allow") { Btn::Primary } else { Btn::Outline };
                (visible(&option.name).into_owned(), kind, Message::ExternalPermission(permission.answer(Some(option))))
            })
            .collect();
        if !permission.offers_refusal() {
            answers.push((fl!("external-decline"), Btn::Outline, Message::ExternalPermission(permission.answer(None))));
        }
        answers
    }

    /// A name and its exact value. Long words wrap, so nothing is cut off.
    fn permission_field<'a>(name: impl Into<std::borrow::Cow<'a, str>> + 'a, value: &'a str) -> Element<'a, Message> {
        let value = if value.is_empty() {
            muted(fl!("external-approval-empty"), 12.5)
        } else {
            text(value).size(12.5).font(cosmic::font::mono())
        };
        Column::new()
            .push(muted(name, 11.5).wrapping(Wrapping::WordOrGlyph).width(Length::Fill))
            .push(value.wrapping(Wrapping::WordOrGlyph).width(Length::Fill))
            .spacing(2)
            .into()
    }

    /// The operation an external agent asks to run, whole and scrollable, then
    /// the answers. The answers stay in view however long the operation is.
    fn permission_card(permission: &crate::external::PendingPermission) -> Element<'_, Message> {
        let mut details = Column::new().spacing(8).width(Length::Fill).push(
            Row::new()
                .push(lucide(icons::SHIELD_CHECK, 15))
                .push(
                    text(permission.heading())
                        .size(14.0)
                        .font(semibold())
                        .wrapping(Wrapping::WordOrGlyph)
                        .width(Length::Fill),
                )
                .spacing(8)
                .align_y(Alignment::Start),
        );
        let mut notes = Column::new().spacing(6).width(Length::Fill);
        match &permission.body {
            Body::Unread | Body::Reading(_) => notes = notes.push(muted(fl!("external-approval-loading"), 12.0)),
            Body::TooLong => notes = notes.push(muted(fl!("external-approval-too-long"), 12.0)),
            Body::Failed(error) => {
                let retry = Message::ExternalApproval(approval::Message::Retry(permission.card()));
                notes = notes.push(
                    Row::new()
                        .push(muted(error.as_str(), 12.0).width(Length::Fill))
                        .push(text_button(None, fl!("retry"), Btn::Outline, 26.0, Some(retry)))
                        .spacing(8)
                        .align_y(Alignment::Center),
                );
            }
            Body::Shown(operation) => {
                details = details
                    .push(Self::permission_field(fl!("external-approval-kind"), &operation.kind))
                    .push(Self::permission_field(fl!("external-approval-tool-call"), &operation.tool_call_id));
                for (name, value) in &operation.fields {
                    details = details.push(Self::permission_field(name.as_str(), value));
                }
                if operation.incomplete {
                    notes = notes.push(text(fl!("external-approval-incomplete")).size(12.0));
                }
                notes = notes.push(muted(fl!("external-approval-fields", count = operation.fields.len()), 12.0));
            }
        }
        if let Some(problem) = &permission.problem {
            notes = notes.push(text(problem.as_str()).size(12.0));
        }
        let answers: Vec<Element<'_, Message>> = Self::permission_answers(permission)
            .into_iter()
            .map(|(label, kind, message)| {
                text_button(None, label, kind, 30.0, (!permission.sending).then_some(message)).into()
            })
            .collect();
        let card = container(
            Column::new()
                .push(
                    container(scrollable(container(details).padding([0, 12, 0, 0])).width(Length::Fill))
                        .max_height(200.0),
                )
                .push(notes)
                .push(widget::flex_row(answers).column_spacing(8).row_spacing(8))
                .spacing(10)
                .padding(14),
        )
        .width(Length::Fill)
        .class(theme::Container::custom(styles::question_card));
        // A changed request is a new widget: it starts at the top, and a press
        // that began on the old buttons does not count.
        widget::id_container(card, widget::Id::new(format!("external-approval-{}", permission.serial()))).into()
    }

    /// All pending permission cards, which scroll together when they do not fit.
    fn permission_cards(state: &crate::external::ExternalState) -> Option<Element<'_, Message>> {
        let mut cards = Column::new().spacing(8).width(Length::Fill);
        if let Some(notice) = &state.notice {
            let dismiss = Message::ExternalApproval(approval::Message::Dismiss(state.id.clone()));
            cards = cards.push(
                Row::new()
                    .push(container(Self::warning_card(notice)).width(Length::Fill))
                    .push(icon_button(icons::X, 12, 22.0, Btn::Ghost, Some(dismiss)))
                    .spacing(6)
                    .align_y(Alignment::Center),
            );
        }
        let unconfirmed = state.unconfirmed_answers();
        if let Some(can_retry) = unconfirmed {
            let retry = Message::ExternalApproval(approval::Message::Recheck(state.id.clone()));
            cards = cards.push(
                Row::new()
                    .push(text(fl!("external-approval-unconfirmed")).size(12.0).width(Length::Fill))
                    .push(text_button(None, fl!("retry"), Btn::Outline, 26.0, can_retry.then_some(retry)))
                    .spacing(8)
                    .align_y(Alignment::Center),
            );
        }
        for permission in &state.permissions {
            cards = cards.push(Self::permission_card(permission));
        }
        (state.notice.is_some() || unconfirmed.is_some() || !state.permissions.is_empty())
            .then(|| container(scrollable(cards).width(Length::Fill)).max_height(320.0).into())
    }

    fn question_card(question: presented::Question) -> Element<'static, Message> {
        let mut header = Column::new().spacing(4).push(
            Row::new()
                .push(lucide(icons::MESSAGE_CIRCLE_QUESTION, 15))
                .push(
                    text(question.question)
                        .size(14.0)
                        .font(semibold())
                        .width(Length::Fill),
                )
                .spacing(8)
                .align_y(Alignment::Start),
        );
        if let Some(reason) = question.reason {
            header = header.push(
                container(muted(reason, 12.5)).padding([0, 0, 0, 23]),
            );
        }
        let mut body = Column::new()
            .push(container(header).padding([14, 14, 4, 14]))
            .width(Length::Fill);
        if !question.options.is_empty() {
            let mut options = Column::new().spacing(6);
            for (index, option) in question.options.into_iter().enumerate() {
                let badge = container(text((index + 1).to_string()).size(12.0).font(semibold()))
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .center_x(Length::Fixed(22.0))
                    .center_y(Length::Fixed(22.0))
                    .class(theme::Container::custom(styles::option_badge(false)));
                options = options.push(
                    button::custom(
                        Row::new()
                            .push(badge)
                            .push(text(option.clone()).size(14.0).font(medium()).width(Length::Fill))
                            .spacing(10)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 12])
                    .class(styles::question_option(false))
                    .on_press(Message::AnswerQuestion(option)),
                );
            }
            body = body.push(container(options).padding([8, 14, 14, 14]));
        } else {
            body = body.push(widget::Space::new().height(Length::Fixed(10.0)));
        }
        container(body)
            .width(Length::Fill)
            .class(theme::Container::custom(styles::question_card))
            .into()
    }

    fn warning_card(warning: &str) -> Element<'_, Message> {
        container(
            Row::new()
                .push(lucide(icons::TRIANGLE_ALERT, 14))
                .push(text(warning).size(12.0))
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .class(theme::Container::custom(styles::warning_card))
        .into()
    }

    fn is_dark() -> bool {
        theme::active().theme_type.is_dark()
    }

    fn message_list<'a>(
        &'a self,
        session: &'a LocalSession,
        compact: bool,
    ) -> Element<'a, Message> {
        let mut column = Column::new()
            .spacing(if compact { 12 } else { 20 })
            .width(Length::Fill)
            .max_width(CONTENT_WIDTH);
        for (index, message) in session.messages.iter().enumerate() {
            if message.is_visibly_empty() && !message.in_progress {
                continue;
            }
            column = column.push(self.message_bubble(&session.messages, message, index, compact));
        }
        if let Some(error) = &self.error {
            column = column.push(Self::error_card(error, None));
        }
        let padding: [u16; 4] = if compact { [4, 4, 4, 4] } else { [24, 24, 16, 24] };
        scrollable(container(column).center_x(Length::Fill).padding(padding))
            .id(CHAT_SCROLL_ID.clone())
            .on_scroll(Message::ChatScrolled)
            .direction(cosmic::iced::widget::scrollable::Direction::Vertical(
                cosmic::iced::widget::scrollable::Scrollbar::new()
                    .width(6)
                    .scroller_width(4),
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn input_card(&self, compact: bool) -> Element<'_, Message> {
        // On a Workspace page the composer starts a new chat, whatever the open one is doing.
        let home = self.spaces.home();
        let session = self.active_session().filter(|_| home.is_none());
        let streaming = home.is_none() && self.stream.is_active();
        let cancelling = home.is_none() && self.stream.is_cancelling();
        let question = (!streaming && !cancelling)
            .then_some(session)
            .flatten()
            .and_then(|session| presented::pending_question(&session.messages));
        let answer_keys = question
            .as_ref()
            .filter(|_| self.input.text().trim().is_empty())
            .map(|question| question.options.clone())
            .unwrap_or_default();
        let placeholder = if self.voice.is_recording() {
            fl!("listening")
        } else if self.voice.is_processing() {
            fl!("transcribing")
        } else if let Some(question) = &question {
            if question.options.is_empty() {
                fl!("answer-placeholder")
            } else {
                fl!("answer-other-placeholder")
            }
        } else if streaming {
            fl!("follow-up-placeholder")
        } else if let Some(workspace) = home {
            fl!("new-chat-in", workspace = workspace.name.as_str())
        } else {
            fl!("ask-anything")
        };
        let external = session.and_then(|session| session.external.as_ref());
        let external_running = external.is_some() && session.is_some_and(|session| session.running);
        let can_submit = !self.voice.is_active() && (home.is_some() || self.active_history_ready());
        let voice_active = self.voice.is_active();
        let has_text = !self.input.text().trim().is_empty();

        let editor = widget::text_editor(&self.input)
            .id(EDITOR_ID.clone())
            .placeholder(placeholder)
            .height(Length::Shrink)
            .min_height(if compact { 28.0 } else { 40.0 })
            .max_height(180.0)
            .size(if compact {
                (self.chat_font_size - 1.0).max(11.0)
            } else {
                self.chat_font_size
            })
            .padding(if compact { [8, 10, 4, 10] } else { [12, 16, 8, 16] })
            .class(cosmic::theme::iced::TextEditor::Custom(Box::new(
                styles::composer_editor,
            )))
            .on_action(Message::EditorAction)
            .key_binding(move |press| {
                let focused = matches!(press.status, text_editor::Status::Focused { .. });
                if focused
                    && !press.modifiers.command()
                    && !press.modifiers.alt()
                    && let Key::Character(c) = &press.key
                    && let Some(option) = c
                        .parse::<usize>()
                        .ok()
                        .and_then(|digit| digit.checked_sub(1))
                        .and_then(|index| answer_keys.get(index))
                {
                    return Some(text_editor::Binding::Custom(Message::AnswerQuestion(
                        option.clone(),
                    )));
                }
                if focused && press.modifiers.command() && !press.modifiers.alt() {
                    if let Key::Character(c) = &press.key {
                        match c.as_str() {
                            "+" | "=" => {
                                return Some(text_editor::Binding::Custom(
                                    Message::AdjustChatFontSize(1.0),
                                ));
                            }
                            "-" | "_" => {
                                return Some(text_editor::Binding::Custom(
                                    Message::AdjustChatFontSize(-1.0),
                                ));
                            }
                            "0" if !press.modifiers.shift() => {
                                return Some(text_editor::Binding::Custom(
                                    Message::ResetChatFontSize,
                                ));
                            }
                            _ => {}
                        }
                    }
                    if press.key.to_latin(press.physical_key) == Some('v') {
                        return Some(text_editor::Binding::Custom(Message::PasteFromClipboard));
                    }
                }
                if focused && matches!(press.key, Key::Named(Named::Enter)) {
                    if streaming && external.is_none() && press.modifiers.command() {
                        Some(text_editor::Binding::Custom(Message::QueueSubmit))
                    } else if press.modifiers.shift() {
                        Some(text_editor::Binding::Enter)
                    } else if can_submit {
                        Some(text_editor::Binding::Custom(Message::Submit))
                    } else if voice_active {
                        None
                    } else {
                        Some(text_editor::Binding::Enter)
                    }
                } else {
                    text_editor::Binding::from_key_press(press)
                }
            });

        let attach = icon_button(
            icons::PLUS,
            16,
            30.0,
            Btn::Ghost,
            (!self.voice.is_active()).then_some(Message::AttachFile),
        );

        let mut toolbar = Row::new()
            .push(attach)
            .push_maybe(session.filter(|_| !compact).and_then(|session| self.workspace_chip(session)))
            .spacing(8)
            .align_y(Alignment::Center);

        if self.live_voice.is_active() {
            let preview = self.live_voice.preview_text().trim();
            if !preview.is_empty() {
                let chars: Vec<char> = preview.chars().collect();
                let compact_preview = if chars.len() > 36 {
                    format!("…{}", chars[chars.len() - 35..].iter().collect::<String>())
                } else {
                    preview.to_string()
                };
                toolbar = toolbar.push(
                    text(compact_preview)
                        .size(12.5)
                        .font(medium())
                        .wrapping(Wrapping::None)
                        .class(theme::Text::Color(styles::active().muted_foreground)),
                );
            }
            if self.voice_reply_generation.is_some() {
                toolbar = toolbar.push(icon_button(
                    icons::PAUSE,
                    13,
                    26.0,
                    Btn::Ghost,
                    Some(Message::StopVoicePlayback),
                ));
            }
        }

        toolbar = toolbar.push(widget::space::horizontal());

        if let Some(state) = external {
            let menu = self.external_menu;
            let choice = |list: &[yuos_agent_protocol::ExternalChoice], current: &Option<String>| {
                current
                    .as_ref()
                    .map(|id| list.iter().find(|choice| &choice.id == id).map_or(id.clone(), |choice| choice.name.clone()))
            };
            if !state.modes.is_empty() {
                toolbar = toolbar.push(crate::pages::dropdown(
                    choice(&state.modes, &state.mode),
                    fl!("mode"),
                    state
                        .modes
                        .iter()
                        .map(|mode| (mode.name.clone(), Message::ExternalSelectMode(mode.id.clone())))
                        .collect(),
                    menu == Some("mode"),
                    Some(Message::ExternalMenu(Some("mode"))),
                    Message::ExternalMenu(None),
                    200.0,
                    false,
                ));
            }
            if !state.models.is_empty() {
                toolbar = toolbar.push(crate::pages::dropdown(
                    choice(&state.models, &state.model),
                    fl!("model"),
                    state
                        .models
                        .iter()
                        .map(|model| (model.name.clone(), Message::ExternalSelectModel(model.id.clone())))
                        .collect(),
                    menu == Some("model"),
                    Some(Message::ExternalMenu(Some("model"))),
                    Message::ExternalMenu(None),
                    260.0,
                    false,
                ));
            }
            if let Some((used, size)) = state.usage.filter(|(_, size)| *size > 0) {
                toolbar = toolbar.push(muted(format!("{}%", used * 100 / size), 11.5));
            }
        }

        if streaming || external_running {
            toolbar = toolbar.push(circle_icon_button(
                icons::SQUARE,
                12,
                30.0,
                Btn::Outline,
                Some(Message::StopStream),
            ));
        } else if cancelling {
            toolbar = toolbar.push(
                container(agent_mark::waiting(15.0))
                    .center_x(Length::Fixed(30.0))
                    .center_y(Length::Fixed(30.0)),
            );
        }

        if self.live_voice.is_listening() {
            toolbar = toolbar.push(
                button::custom(
                    container(agent_mark::skydive_wave(self.live_voice.peak(), 24.0, 20.0))
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(32.0))
                .height(Length::Fixed(30.0))
                .padding(0)
                .class(styles::skydive_pill_icon_btn())
                .on_press(Message::ToggleLiveVoice),
            );
        } else {
            let live_mic_style = if self.live_voice.is_transcribing() {
                Btn::Primary
            } else if self.live_voice.is_waiting_reply() {
                Btn::Outline
            } else {
                Btn::Ghost
            };
            toolbar = toolbar.push(circle_icon_button(
                icons::MIC,
                15,
                30.0,
                live_mic_style,
                (!self.voice.is_active()).then_some(Message::ToggleLiveVoice),
            ));
        }

        let has_payload =
            has_text || !self.attachments.is_empty() || !self.attached_paths.is_empty();
        if streaming && external.is_none() {
            toolbar = toolbar.push(circle_icon_button(
                icons::LIST_PLUS,
                15,
                30.0,
                Btn::Outline,
                (has_payload && !self.queue_pending).then_some(Message::QueueSubmit),
            ));
        }
        // It lights up as the message grows; a file is a message already.
        let written = self.input.text().trim().chars().take(60).count() as f32 / 60.0;
        let glow = if has_text { written.max(0.25) } else { 1.0 };
        toolbar = toolbar.push(
            button::custom(
                container(lucide(icons::ARROW_UP, 15))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .padding(0)
            .class(styles::send_btn(glow))
            .on_press_maybe((has_payload && can_submit).then_some(Message::Submit)),
        );

        // Keep the attachment strip as a permanent slot before `editor` so
        // `EDITOR_ID` stays at child index 1; shifting a custom-ID widget's
        // index in a Column triggers a libcosmic tree-diff panic.
        let attachments_slot: Element<'_, Message> =
            if !self.attachments.is_empty() || !self.attached_paths.is_empty() {
                let mut items: Vec<Element<'_, Message>> = Vec::new();
                for (idx, attachment) in self.attachments.iter().enumerate() {
                    let preview: Element<'_, Message> = if let Some(handle) =
                        self.attachment_previews.get(idx).and_then(|h| h.clone())
                    {
                        cosmic::iced::widget::image(handle)
                            .width(Length::Fixed(56.0))
                            .height(Length::Fixed(56.0))
                            .content_fit(cosmic::iced::ContentFit::Cover)
                            .border_radius(9.0)
                            .into()
                    } else {
                        container(muted(&attachment.name, 10.0))
                            .width(Length::Fixed(56.0))
                            .height(Length::Fixed(56.0))
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .into()
                    };
                    let card = container(preview)
                        .width(Length::Fixed(58.0))
                        .height(Length::Fixed(58.0))
                        .padding(1)
                        .class(theme::Container::custom(styles::thumb_card));
                    let remove = button::custom(
                        container(lucide(icons::X, 10))
                            .center_x(Length::Fill)
                            .center_y(Length::Fill),
                    )
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .padding(0)
                    .class(styles::thumb_close_btn())
                    .on_press(Message::RemoveAttachment(idx));
                    let tile = cosmic::iced::widget::Stack::new().push(card).push(
                        container(remove)
                            .width(Length::Fixed(58.0))
                            .height(Length::Fixed(58.0))
                            .align_x(Alignment::End)
                            .align_y(Alignment::Start)
                            .padding([3, 3, 0, 0]),
                    );
                    items.push(tile.into());
                }
                for (idx, item) in self.attached_paths.iter().enumerate() {
                    let icon_bytes = if item.is_dir {
                        icons::FOLDER
                    } else {
                        icons::FILE_TEXT
                    };
                    let label: String = {
                        let mut chars = item.name.chars();
                        let head: String = chars.by_ref().take(28).collect();
                        if chars.next().is_some() {
                            format!("{head}…")
                        } else {
                            head
                        }
                    };
                    let chip = container(
                        Row::new()
                            .push(lucide(icon_bytes, 14))
                            .push(text(label).size(12.5).font(medium()))
                            .push(
                                button::custom(
                                    container(lucide(icons::X, 11))
                                        .center_x(Length::Fill)
                                        .center_y(Length::Fill),
                                )
                                .width(Length::Fixed(18.0))
                                .height(Length::Fixed(18.0))
                                .padding(0)
                                .class(styles::btn(Btn::Ghost))
                                .on_press(Message::RemoveAttachedPath(idx)),
                            )
                            .spacing(6)
                            .align_y(Alignment::Center),
                    )
                    .padding([5, 8])
                    .class(theme::Container::custom(styles::file_attachment_chip));
                    items.push(chip.into());
                }
                container(widget::flex_row(items).column_spacing(8).row_spacing(6))
                    .padding([10, 14, 4, 14])
                    .into()
            } else {
                // Shrink (not Fixed(0.0)) so Column::push does not drop the slot as void.
                container(widget::Space::new()).into()
            };
        let composer_inner = Column::new()
            .width(Length::Fill)
            .push(attachments_slot)
            .push(editor)
            .push(container(toolbar).padding([6, 12, 10, 9]));

        let composer = container(composer_inner)
            .width(Length::Fill)
            .class(theme::Container::custom(if self.dnd_hovered {
                styles::composer_card_dnd
            } else {
                styles::composer_card
            }));
        // Always there, so that the editor keeps its place in the widget tree.
        let composer = cosmic::iced::widget::stack![
            composer,
            agent_mark::beam(streaming || external_running, styles::COMPOSER_RADIUS)
        ];

        let mut content = Column::new().spacing(8).max_width(CONTENT_WIDTH);
        if let Some(list) = session.and_then(|session| presented::docked(&session.messages)) {
            content = content.push(self.task_dock(list));
        }
        let local_pending = if home.is_none() { self.local_pending_prompts() } else { Vec::new() };
        if streaming || cancelling || !local_pending.is_empty() {
            if let Some(tray) = self.queue.view_with_local(&local_pending, self.queue_pending) {
                content = content.push(tray);
            }
        }
        if let Some(question) = question {
            content = content.push(Self::question_card(question));
        }
        if let Some(state) = external {
            for prompt in &state.queue {
                content = content.push(
                    container(
                        Row::new()
                            .push(lucide(icons::CLOCK, 13))
                            .push(
                                text(prompt.text.clone())
                                    .size(12.5)
                                    .wrapping(Wrapping::None)
                                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                                    .width(Length::Fill),
                            )
                            .push(icon_button(
                                icons::X,
                                12,
                                22.0,
                                Btn::Ghost,
                                Some(Message::ExternalRemoveQueued(prompt.id.clone())),
                            ))
                            .spacing(8)
                            .align_y(Alignment::Center),
                    )
                    .padding([6, 12])
                    .class(theme::Container::custom(styles::card)),
                );
            }
            if let Some(cards) = Self::permission_cards(state) {
                content = content.push(cards);
            }
            if !state.ready && !external_running {
                content = content.push(
                    Row::new()
                        .push(agent_mark::waiting(13.0))
                        .push(muted(fl!("agent-starting", name = state.agent_name.as_str()), 12.0))
                        .spacing(8)
                        .align_y(Alignment::Center),
                );
            }
        }
        content = content.push(composer);

        let padding: [u16; 4] = if compact { [0, 0, 0, 0] } else { [6, 20, 16, 20] };
        container(content)
            .center_x(Length::Fill)
            .padding(padding)
            .into()
    }

    /// Picks the Workspace of a new chat; a chat stays where it started.
    fn workspace_chip<'a>(&'a self, session: &'a LocalSession) -> Option<Element<'a, Message>> {
        const MENU: &str = "workspace";
        let fresh = session.remote_id.is_none()
            && session.provisional_remote_id.is_none()
            && session.messages.is_empty()
            && !session.temporary
            && session.external.is_none();
        if !fresh {
            return None;
        }
        let current = session.workspace_id.as_deref();
        let open = self.external_menu == Some(MENU);
        let trigger = button::custom(
            container(
                Row::new()
                    .push(lucide(icons::FOLDER, 14))
                    .push(
                        text(current.and_then(|id| self.spaces.get(id)).map_or_else(|| fl!("no-workspace"), |workspace| workspace.name.clone()))
                            .size(13.0),
                    )
                    .push(lucide(icons::CHEVRON_DOWN, 12))
                    .spacing(6)
                    .align_y(Alignment::Center),
            )
            .center_y(Length::Fill),
        )
        .height(Length::Fixed(30.0))
        .padding([0, 8])
        .class(styles::btn(Btn::Subtle))
        .on_press(Message::ExternalMenu((!open).then_some(MENU)));
        if !open {
            return Some(trigger.into());
        }
        let item = |icon: Option<&'static [u8]>, label: String, checked: bool, message: Message| {
            button::custom(
                container(
                    Row::new()
                        .push_maybe(icon.map(|icon| lucide(icon, 14)))
                        .push(text(label).size(14.0).width(Length::Fill))
                        .push_maybe(checked.then(|| lucide(icons::CHECK, 14)))
                        .spacing(8)
                        .align_y(Alignment::Center),
                )
                .center_y(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fixed(32.0))
            .padding([0, 8])
            .class(styles::btn(Btn::Ghost))
            .on_press(message)
        };
        let mut menu = Column::new()
            .push(item(None, fl!("no-workspace"), current.is_none(), Message::SetChatWorkspace(None)))
            .push(container(hrule()).padding([4, 0]));
        for workspace in self.spaces.records() {
            menu = menu.push(item(
                Some(icons::FOLDER),
                workspace.name.clone(),
                current == Some(&workspace.id),
                Message::SetChatWorkspace(Some(workspace.id.clone())),
            ));
        }
        if !self.spaces.records().is_empty() {
            menu = menu.push(container(hrule()).padding([4, 0]));
        }
        menu = menu.push(item(Some(icons::PLUS), fl!("new-workspace"), false, Self::create_workspace()));
        Some(
            widget::popover(trigger)
                .popup(
                    container(scrollable(menu).height(Length::Shrink))
                        .max_height(320.0)
                        .width(Length::Fixed(240.0))
                        .padding(4)
                        .class(theme::Container::custom(styles::card)),
                )
                // A point flips the menu above the composer, which sits at the window's edge.
                .position(widget::popover::Position::Point(cosmic::iced::Point::new(0.0, -4.0)))
                .on_close(Message::ExternalMenu(None))
                .into(),
        )
    }

    fn create_workspace() -> Message {
        Message::Workspaces(crate::workspaces::Message::Open(crate::workspaces::Dialog::Create {
            name: String::new(),
        }))
    }

    /// The Workspace page's list of its chats.
    fn workspace_chats(&self, workspace: &str) -> Element<'_, Message> {
        let mut rows = Column::new();
        for (position, (index, session)) in self
            .listed_chats()
            .1
            .remove(&Some(workspace))
            .unwrap_or_default()
            .into_iter()
            .enumerate()
        {
            if position > 0 {
                rows = rows.push(hrule());
            }
            rows = rows.push(
                button::custom(
                    container(
                        Row::new()
                            .push(
                                text(session.display_title())
                                    .size(14.0)
                                    .wrapping(Wrapping::None)
                                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                                    .width(Length::Fill),
                            )
                            .push(muted(session.relative_label(), 12.0))
                            .spacing(12)
                            .align_y(Alignment::Center),
                    )
                    .center_y(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fixed(44.0))
                .padding([0, 8])
                .class(styles::btn(Btn::Ghost))
                .on_press(Message::SelectSession(index)),
            );
        }
        rows.into()
    }

    fn visible_chats(&self) -> impl Iterator<Item = (usize, &LocalSession)> {
        self.sessions.iter().enumerate().filter(|(_, session)| {
            !session.temporary
                && !session.archived
                && (session.remote_id.is_some()
                    || !session.messages.is_empty()
                    || session.external.is_some())
        })
    }

    /// Listed chats, newest first: child conversations by their visible parent,
    /// the others by Workspace, with `None` for the Chats section.
    #[allow(clippy::type_complexity)]
    fn listed_chats(
        &self,
    ) -> (
        HashMap<&str, Vec<(usize, &LocalSession)>>,
        HashMap<Option<&str>, Vec<(usize, &LocalSession)>>,
    ) {
        let parents = self
            .visible_chats()
            .filter_map(|(_, session)| session.remote_id.as_deref())
            .collect::<HashSet<_>>();
        let mut children: HashMap<&str, Vec<(usize, &LocalSession)>> = HashMap::new();
        let mut places: HashMap<Option<&str>, Vec<(usize, &LocalSession)>> = HashMap::new();
        for (index, session) in self.visible_chats() {
            let parent = session.parent_id.as_deref().filter(|parent| parents.contains(parent));
            let place = session.workspace_id.as_deref().filter(|id| self.spaces.get(id).is_some());
            match parent {
                Some(parent) => children.entry(parent).or_default().push((index, session)),
                None => places.entry(place).or_default().push((index, session)),
            }
        }
        for list in children.values_mut().chain(places.values_mut()) {
            list.sort_by(|(idx_a, a), (idx_b, b)| {
                b.last_ts_ms.cmp(&a.last_ts_ms).then_with(|| idx_b.cmp(idx_a))
            });
        }
        (children, places)
    }

    fn nav_item(
        icon: &'static [u8],
        label: String,
        active: bool,
        on_press: Option<Message>,
        badge: usize,
    ) -> Element<'static, Message> {
        let mut row = Row::new()
            .push(lucide(icon, 16))
            .push(text(label).size(14.0).font(if active { medium() } else { cosmic::font::default() }))
            .spacing(8)
            .align_y(Alignment::Center);
        if badge > 0 {
            row = row.push(widget::space::horizontal()).push(
                container(
                    text(if badge > 99 { "99+".to_string() } else { badge.to_string() })
                        .size(10.0),
                )
                .padding([2, 4])
                .class(theme::Container::custom(styles::badge)),
            );
        }
        button::custom(container(row).center_y(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fixed(32.0))
            .padding([0, 8])
            .class(styles::btn(Btn::Nav { active }))
            .on_press_maybe(on_press)
            .into()
    }

    /// A collapsible sidebar section with one action on its right.
    fn section_header(
        label: String,
        open: bool,
        toggle: Message,
        icon: &'static [u8],
        action: Message,
    ) -> Element<'static, Message> {
        Row::new()
            .push(
                button::custom(
                    container(
                        Row::new()
                            .push(text(label).size(12.0).font(medium()))
                            .push(lucide(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 12))
                            .spacing(4)
                            .align_y(Alignment::Center),
                    )
                    .center_y(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fixed(32.0))
                .padding([0, 8])
                .class(styles::btn(Btn::Subtle))
                .on_press(toggle),
            )
            .push(icon_button(icon, 14, 28.0, Btn::Ghost, Some(action)))
            .align_y(Alignment::Center)
            .into()
    }

    /// Rows hanging off the row above them.
    fn nested<'a>(rows: Column<'a, Message, cosmic::Theme>) -> Element<'a, Message> {
        Row::new()
            .push(widget::Space::new().width(Length::Fixed(15.0)))
            .push(vrule())
            .push(rows.spacing(4))
            .spacing(4)
            .height(Length::Shrink)
            .into()
    }

    fn menu_item(icon: &'static [u8], label: String, message: Message) -> Element<'static, Message> {
        button::custom(
            container(
                Row::new()
                    .push(lucide(icon, 14))
                    .push(text(label).size(14.0))
                    .spacing(8)
                    .align_y(Alignment::Center),
            )
            .center_y(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(32.0))
        .padding([0, 8])
        .class(styles::btn(Btn::Ghost))
        .on_press(message)
        .into()
    }

    fn workspace_row<'a>(
        &'a self,
        workspace: &'a yuos_agent_protocol::workspaces::Workspace,
        open: bool,
    ) -> Element<'a, Message> {
        use crate::workspaces::{Dialog, Message as Spaces};

        let id = &workspace.id;
        let active = self.spaces.home().is_some_and(|home| &home.id == id);
        let chevron = button::custom(lucide(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 14))
            .padding(1)
            .class(styles::btn(Btn::Ghost))
            .on_press(Message::ToggleSpace(id.clone()));
        let label = button::custom(
            container(
                Row::new()
                    .push(chevron)
                    .push(lucide(icons::FOLDER, 16))
                    .push(
                        text(&workspace.name)
                            .size(14.0)
                            .font(if active { medium() } else { cosmic::font::default() })
                            .wrapping(Wrapping::None)
                            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                            .width(Length::Fill),
                    )
                    .spacing(8)
                    .align_y(Alignment::Center),
            )
            .center_y(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(32.0))
        .padding([0, 8])
        .class(styles::btn(Btn::Nav { active }))
        .on_press(Message::Workspaces(Spaces::Select(id.clone())));
        let menu_open = self.space_menu.as_ref() == Some(id);
        let mut row = Row::new().push(label).spacing(2).align_y(Alignment::Center);
        if menu_open || self.hovered_space.as_ref() == Some(id) {
            row = row
                .push(icon_button(icons::ELLIPSIS, 14, 22.0, Btn::Ghost, Some(Message::SpaceMenu(Some(id.clone())))))
                .push(icon_button(icons::PLUS, 14, 22.0, Btn::Ghost, Some(Message::NewChatIn(id.clone()))));
        }
        // Always a popover: swapping the row's root would lose its exit event.
        let row = widget::popover(
            widget::mouse_area(row)
                .on_enter(Message::HoverSpace(id.clone(), true))
                .on_exit(Message::HoverSpace(id.clone(), false)),
        );
        if !menu_open {
            return row.into();
        }
        let rename = Dialog::Rename { id: id.clone(), name: workspace.name.clone() };
        let menu = container(
            Column::new()
                .push(Self::menu_item(icons::PENCIL, fl!("rename"), Message::Workspaces(Spaces::Open(rename))))
                .push(Self::menu_item(
                    icons::TRASH_2,
                    fl!("delete"),
                    Message::Workspaces(Spaces::Open(Dialog::Delete { id: id.clone() })),
                ))
                .width(Length::Fixed(192.0)),
        )
        .padding(4)
        .class(theme::Container::custom(styles::card));
        row.popup(menu)
            .position(widget::popover::Position::Bottom)
            .on_close(Message::SpaceMenu(None))
            .into()
    }

    /// "New chat" starts a Yu conversation; its chevron picks Yu or an installed external agent.
    fn new_chat_button(&self) -> Element<'_, Message> {
        let trigger = Row::new()
            .push(
                text_button(Some(icons::PLUS), fl!("new-session"), Btn::Primary, 32.0, Some(Message::NewSession))
                    .width(Length::Fill),
            )
            .push(icon_button(icons::CHEVRON_DOWN, 14, 32.0, Btn::Primary, Some(Message::ToggleAgentPicker)))
            .spacing(2);
        if !self.agent_picker_open {
            return trigger.into();
        }
        let item = |label: String, message: Message| {
            button::custom(text(label).size(13.0).font(medium()))
                .width(Length::Fill)
                .padding([6, 8])
                .class(styles::btn(Btn::Ghost))
                .on_press(message)
        };
        let mut menu = Column::new().spacing(2).push(item("Yu Agent".into(), Message::NewSession));
        for agent in self.external_agents.iter().filter(|agent| agent.available) {
            menu = menu.push(item(agent.name.clone(), Message::NewExternalAgentSession(agent.id.clone())));
        }
        widget::popover(trigger)
            .popup(
                container(scrollable(menu).height(Length::Shrink))
                    .max_height(360.0)
                    .width(Length::Fixed(SIDEBAR_WIDTH - 32.0))
                    .padding(4)
                    .class(theme::Container::custom(styles::card)),
            )
            .position(widget::popover::Position::Bottom)
            .on_close(Message::ToggleAgentPicker)
            .into()
    }

    /// A conversation row followed, when expanded, by its child conversations.
    fn session_tree<'a>(
        &'a self,
        session: &'a LocalSession,
        index: usize,
        children: &HashMap<&'a str, Vec<(usize, &'a LocalSession)>>,
    ) -> Element<'a, Message> {
        let kids = session.remote_id.as_deref().and_then(|id| children.get(id));
        let open = kids.is_some()
            && !session
                .remote_id
                .as_ref()
                .is_some_and(|id| self.collapsed_sessions.contains(id));
        let row = self.session_row(session, index, kids.map(|_| open));
        let Some(kids) = kids.filter(|_| open) else {
            return row;
        };
        let nested = kids.iter().fold(Column::new(), |column, (child_index, child)| {
            column.push(self.session_tree(child, *child_index, children))
        });
        Column::new().push(row).push(Self::nested(nested)).spacing(4).into()
    }

    /// `branch` is `Some(expanded)` when the conversation has child conversations.
    fn session_row<'a>(
        &'a self,
        session: &'a LocalSession,
        index: usize,
        branch: Option<bool>,
    ) -> Element<'a, Message> {
        if self.renaming_session == Some(index) {
            let ready = !self.rename_session_title.trim().is_empty();
            return Row::new()
                .push(
                    widget::text_input(fl!("conversation-title"), &self.rename_session_title)
                        .size(12.5)
                        .padding([5, 8])
                        .style(styles::input())
                        .on_input(Message::RenameSessionChanged)
                        .on_submit(|_| Message::SaveRenamedSession),
                )
                .push(icon_button(icons::CHECK, 14, 26.0, Btn::Ghost, ready.then_some(Message::SaveRenamedSession)))
                .push(icon_button(icons::X, 14, 26.0, Btn::Ghost, Some(Message::CancelRenameSession)))
                .align_y(Alignment::Center)
                .into();
        }
        let active = !self.page_open() && index == self.sessions.active_index();
        let working = session.running
            || ((self.stream.is_active() || self.stream.is_cancelling())
                && self.stream.session_index() == Some(index));
        let indicator: Option<Element<'_, Message>> = if session.waiting {
            Some(lucide(icons::SHIELD_CHECK, 14).into())
        } else if working {
            Some(agent_mark::braille_spinner(14.0))
        } else if let (Some(open), Some(id)) = (branch, session.remote_id.as_ref()) {
            Some(
                button::custom(lucide(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 14))
                    .padding(0)
                    .class(styles::btn(Btn::Ghost))
                    .on_press(Message::ToggleSessionChildren(id.clone()))
                    .into(),
            )
        } else {
            None
        };
        let mut label = Row::new()
            .push_maybe(indicator.map(|indicator| {
                container(indicator)
                    .width(Length::Fixed(16.0))
                    .height(Length::Fixed(16.0))
                    .center_x(Length::Fixed(16.0))
                    .center_y(Length::Fixed(16.0))
            }))
            .push(
                container(
                    text(session.display_title())
                        .size(12.5)
                        .font(if active { medium() } else { cosmic::font::default() })
                        .wrapping(Wrapping::None)
                        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                        .width(Length::Fill),
                )
                .width(Length::Fill)
                .clip(true),
            )
            .spacing(8)
            .align_y(Alignment::Center);
        if session.legacy {
            label = label.push(muted(fl!("read-only"), 9.0).wrapping(Wrapping::None));
        }
        if let Some(external) = &session.external {
            label = label.push(muted(external.agent_name.to_uppercase(), 9.0).wrapping(Wrapping::None));
        }
        let select = button::custom(label)
            .width(Length::Fill)
            .padding([6, 8])
            .class(styles::btn(Btn::Nav { active }))
            .on_press(Message::SelectSession(index));
        let menu_open = self.session_menu == Some(index);
        let show_more = session.manageable
            && (menu_open || self.hovered_session == Some(index))
            && !working;
        let more: Element<'_, Message> = if show_more {
            icon_button(icons::ELLIPSIS, 14, 22.0, Btn::Ghost, Some(Message::SessionMenu(Some(index))))
        } else {
            widget::Space::new().width(Length::Fixed(22.0)).into()
        };
        let row = Row::new()
            .push(select)
            .push(more)
            .spacing(4)
            .padding([0, 4, 0, 0])
            .align_y(Alignment::Center);
        let row = widget::popover(
            widget::mouse_area(row)
                .on_enter(Message::HoverSession(index, true))
                .on_exit(Message::HoverSession(index, false)),
        );
        if !menu_open {
            return row.into();
        }
        let menu = container(
            Column::new()
                .push(Self::menu_item(icons::PENCIL, fl!("rename"), Message::BeginRenameSession(index)))
                .push_maybe(session.external.is_none().then(|| Self::menu_item(icons::GIT_FORK, fl!("fork-session"), Message::ForkSession(index))))
                .push(container(hrule()).padding([4, 0]))
                .push(Self::menu_item(icons::ARCHIVE, fl!("archive"), Message::ArchiveSession(index)))
                .width(Length::Fixed(192.0)),
        )
        .padding(4)
        .class(theme::Container::custom(styles::card));
        row.popup(menu)
            .position(widget::popover::Position::Bottom)
            .on_close(Message::SessionMenu(None))
            .into()
    }

    /// Title and content matches as one flat list, like Orca's session
    /// search: Most relevant (title, then matching message count) or Newest.
    fn search_results<'a>(
        &'a self,
        query: &str,
    ) -> Element<'a, Message> {
        let p = styles::active();
        let hits = self
            .session_hits
            .iter()
            .map(|hit| (hit.id.as_str(), hit))
            .collect::<HashMap<_, _>>();
        let mut results = self
            .visible_chats()
            .filter_map(|(index, session)| {
                let id = session.remote_id.as_deref().unwrap_or_default();
                let hit = hits.get(id).copied();
                let titled = format!("{} {id}", session.display_title().to_lowercase()).contains(query);
                (titled || hit.is_some()).then_some((index, session, hit, titled))
            })
            .collect::<Vec<_>>();
        results.sort_by(|a, b| {
            let newer = b.1.last_ts_ms.cmp(&a.1.last_ts_ms).then_with(|| b.0.cmp(&a.0));
            if self.search_newest {
                return newer;
            }
            let rank = |(_, _, hit, titled): &(usize, &LocalSession, Option<&SessionSearchHit>, bool)| {
                (*titled, hit.map_or(0, |hit| hit.matches))
            };
            rank(b).cmp(&rank(a)).then(newer)
        });
        if results.is_empty() {
            return container(muted(fl!("search-empty"), 11.0)).padding([8, 12]).into();
        }
        let sort = |label: String, newest: bool| -> Element<'static, Message> {
            let active = self.search_newest == newest;
            button::custom(text(label).size(11.0))
                .padding([2, 6])
                .class(styles::btn(Btn::Nav { active }))
                .on_press_maybe((!active).then_some(Message::ToggleSearchSort))
                .into()
        };
        let header = Row::new()
            .push(muted(fl!("search-results", count = results.len()), 10.0))
            .push(widget::space::horizontal())
            .push(sort(fl!("sort-relevant"), false))
            .push(sort(fl!("sort-newest"), true))
            .spacing(4)
            .align_y(Alignment::Center);
        let mut list = Column::new().push(container(header).padding([0, 12, 4, 12])).spacing(4);
        for (index, session, hit, _) in results {
            let row = self.session_row(session, index, None);
            let Some(hit) = hit else {
                list = list.push(row);
                continue;
            };
            let role = if hit.role == "user" { fl!("you") } else { fl!("agent") };
            let evidence = cosmic::iced::widget::rich_text([
                cosmic::iced::widget::span::<(), _>(format!("{role}: ")).font(medium()).color(p.foreground),
                cosmic::iced::widget::span(hit.before.as_str()),
                cosmic::iced::widget::span(hit.matched.as_str())
                    .font(medium())
                    .color(p.foreground)
                    .background(p.sidebar_accent)
                    .padding([0, 2]),
                cosmic::iced::widget::span(hit.after.as_str()),
            ])
            .size(11.0)
            .class(theme::Text::Color(p.muted_foreground))
            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(2)))
            .width(Length::Fill);
            list = list.push(
                Column::new()
                    .push(row)
                    .push(container(evidence).padding([0, 12, 4, 36])),
            );
        }
        list.into()
    }

    fn sidebar_view(&self) -> Element<'_, Message> {
        let p = styles::active();
        let brand = Row::new()
            .push(
                container(Self::brand_symbol(24.0))
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .center_x(Length::Fixed(28.0))
                    .center_y(Length::Fixed(28.0)),
            )
            .push(text("Yu OS").size(15.0).font(semibold()))
            .push(widget::space::horizontal())
            .push(icon_button(
                if p.dark { icons::SUN } else { icons::MOON },
                14,
                28.0,
                Btn::Ghost,
                Some(Message::ToggleTheme),
            ))
            .spacing(8)
            .align_y(Alignment::Center);
        let header = Column::new()
            .push(title_bar(container(brand).padding([6, 8])))
            .push(container(self.new_chat_button()).padding([0, 8]))
            .spacing(8)
            .padding(8);

        let page = |target: Page| self.page == target && !self.activities.is_visible()
            && !self.spaces.is_visible() && !self.memory.is_visible();
        let nav = Column::new()
            .push(Self::nav_item(
                icons::TARGET,
                fl!("activities"),
                self.activities.is_visible(),
                (!self.voice.is_active()).then_some(Message::Activities(crate::activities::Message::Show)),
                0,
            ))
            .push(Self::nav_item(
                icons::BRAIN,
                fl!("memory-center"),
                self.memory.is_visible(),
                Some(Message::Memory(crate::memory_center::Message::Show)),
                0,
            ))
            .push(Self::nav_item(icons::INBOX, fl!("inbox"), page(Page::Inbox), Some(Message::Navigate(Page::Inbox)), 0))
            .push(Self::nav_item(icons::CLOCK, fl!("automations"), page(Page::Automations), Some(Message::Navigate(Page::Automations)), 0))
            .push(Self::nav_item(icons::WIFI, fl!("connect-phone"), page(Page::Phone), Some(Message::Navigate(Page::Phone)), 0));

        let (children, mut places) = self.listed_chats();
        let mut spaces = Column::new().push(Self::section_header(
            fl!("workspaces"),
            self.spaces_open,
            Message::ToggleSpacesSection,
            icons::PLUS,
            Self::create_workspace(),
        ));
        if self.spaces_open {
            for workspace in self.spaces.records() {
                let open = self.expanded_spaces.contains(&workspace.id);
                spaces = spaces.push(self.workspace_row(workspace, open));
                let chats = places.remove(&Some(&workspace.id)).unwrap_or_default();
                if open && !chats.is_empty() {
                    let rows = chats.into_iter().fold(Column::new(), |rows, (index, session)| {
                        rows.push(self.session_tree(session, index, &children))
                    });
                    spaces = spaces.push(container(Self::nested(rows)).padding([2, 0]));
                }
            }
        }

        let query = self.session_filter.trim().to_lowercase();
        let mut sessions = Column::new().push(Self::section_header(
            fl!("chats"),
            self.sessions_open,
            Message::ToggleSessionsSection,
            if self.session_search_open { icons::X } else { icons::SEARCH },
            Message::ToggleSessionSearch,
        ));
        if self.sessions_open {
            if self.session_search_open {
                let search = widget::text_input(fl!("search-sessions"), &self.session_filter)
                    .id(SESSION_SEARCH_ID.clone())
                    .size(14.0)
                    .padding([6, 8])
                    .style(styles::input())
                    .on_input(Message::SessionFilterChanged);
                sessions = sessions.push(container(search).padding([0, 8, 8, 8]));
            }
            if let Some(error) = self.sessions.error() {
                sessions = sessions.push(container(colored(error, 12.0, p.destructive)).padding([0, 8, 8, 8]));
            }
            if !query.is_empty() {
                sessions = sessions.push(self.search_results(&query));
            } else {
                let mut buckets: [Vec<(usize, &LocalSession)>; 4] = Default::default();
                for (index, session) in places.remove(&None).unwrap_or_default() {
                    buckets[date_bucket(session.last_ts_ms)].push((index, session));
                }
                for (label, list) in bucket_labels().into_iter().zip(buckets) {
                    if list.is_empty() {
                        continue;
                    }
                    let mut rows = Column::new().spacing(4);
                    for (index, session) in list {
                        rows = rows.push(self.session_tree(session, index, &children));
                    }
                    let label = colored(label, 10.0, styles::alpha(p.muted_foreground, 0.7)).font(medium());
                    let group = Column::new().push(container(label).padding([8, 8, 4, 8])).push(rows);
                    sessions = sessions.push(container(group).padding([0, 0, 8, 0]));
                }
            }
        }
        let content = scrollable(
            Column::new()
                .push(nav)
                .push(spaces)
                .push(sessions)
                .padding([0, 8, 8, 8])
                .spacing(16),
        )
        .direction(cosmic::iced::widget::scrollable::Direction::Vertical(
            cosmic::iced::widget::scrollable::Scrollbar::new().width(0).scroller_width(0),
        ))
        .height(Length::Fill);

        let models = self.bridge.models();
        let provider = models
            .map(|models| models.provider.as_str())
            .filter(|provider| !provider.trim().is_empty())
            .unwrap_or("unconfigured");
        let model = models.map(|models| models.model.as_str()).unwrap_or_default();
        let ready = provider != "mock" && provider != "unconfigured";
        let provider = if provider == "unconfigured" {
            fl!("provider-unconfigured")
        } else {
            provider.to_string()
        };
        let initial = self
            .hostname
            .chars()
            .next()
            .map_or("U".to_string(), |ch| ch.to_uppercase().to_string());
        let avatar_badge: Element<'_, Message> = if let Some(avatar) = &self.user_avatar {
            container(
                cosmic::widget::image(avatar.clone())
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0)),
            )
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(28.0))
            .center_x(Length::Fixed(28.0))
            .center_y(Length::Fixed(28.0))
            .class(theme::Container::custom(styles::avatar))
            .into()
        } else {
            container(text(initial).size(12.0))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .center_x(Length::Fixed(28.0))
                .center_y(Length::Fixed(28.0))
                .class(theme::Container::custom(styles::avatar))
                .into()
        };
        let settings_active = self.page == Page::Settings
            && !self.activities.is_visible()
            && !self.spaces.is_visible()
            && !self.memory.is_visible();
        let footer = button::custom(
            Row::new()
                .push(avatar_badge)
                .push(
                    Column::new()
                        .push(text(self.hostname.as_str()).size(12.0).font(medium()))
                        .push(
                            Row::new()
                                .push(Self::status_dot(ready, 6.0))
                                .push(
                                    container(
                                        muted(
                                            if model.is_empty() {
                                                provider
                                            } else {
                                                format!("{provider} · {model}")
                                            },
                                            10.0,
                                        )
                                        .wrapping(Wrapping::None)
                                        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                                        .width(Length::Fill),
                                    )
                                    .width(Length::Fill)
                                    .clip(true),
                                )
                                .spacing(4)
                                .align_y(Alignment::Center),
                        ),
                )
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .class(styles::btn(Btn::Nav { active: settings_active }))
        .on_press(Message::Navigate(Page::Settings));

        Column::new()
            .push(header)
            .push(content)
            .push(container(footer).padding(12).padding([12, 12]))
            .height(Length::Fill)
            .into()
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/views.rs"));
}
