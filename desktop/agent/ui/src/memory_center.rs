use crate::{Message as AppMessage, bridge, fl};
use yuos_agent_protocol::{
    BridgeEndpoint, MemoryEntry, MemoryForgetRequest, MemoryInspectRequest, MemoryInventory,
    MemoryKind, MemoryReadRequest, MemoryReference, MemoryUpdateRequest,
};
use cosmic::iced::{Alignment, Background, Length, widget::text_editor};
use cosmic::{
    Element,
    app::Task,
    theme,
    widget::{self, Column, Row, button, container, scrollable, text},
};

use crate::icons::{self, lucide};
use crate::pages::{hrule, sm_button, text_field};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted, semibold};

#[derive(Clone, Debug)]
pub enum Message {
    Show,
    Close,
    Refresh,
    Kind(MemoryKind),
    Query(String),
    Open(MemoryReference),
    Listed(u64, Result<MemoryInventory, String>),
    Read(u64, Result<MemoryEntry, String>),
    New,
    Correction,
    Edit,
    CancelEdit,
    Name(String),
    Content(text_editor::Action),
    Save,
    Saved(u64, Result<MemoryEntry, String>),
    AskForget,
    Keep,
    Forget,
    Forgotten(u64, Result<serde_json::Value, String>),
}

struct Editor {
    name: String,
    revision: String,
    content: text_editor::Content,
}
#[derive(Default)]
pub struct MemoryCenter {
    visible: bool,
    generation: u64,
    kind: MemoryKind,
    query: String,
    inventory: MemoryInventory,
    selected: Option<MemoryEntry>,
    editor: Option<Editor>,
    confirm: bool,
    busy: bool,
    error: Option<String>,
}

fn task<F, R>(
    future: F,
    map: impl Fn(Result<R, String>) -> Message + Send + 'static,
) -> Task<AppMessage>
where
    F: std::future::Future<Output = anyhow::Result<R>> + Send + 'static,
    R: Send + 'static,
{
    Task::perform(
        async move { future.await.map_err(|error| format!("{error:#}")) },
        move |result| cosmic::Action::App(AppMessage::Memory(map(result))),
    )
}

impl MemoryCenter {
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn hide(&mut self) {
        self.visible = false;
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
    }
    pub fn update(
        &mut self,
        message: Message,
        endpoint: Option<BridgeEndpoint>,
    ) -> Task<AppMessage> {
        match message {
            Message::Close => {
                self.hide();
                return Task::none();
            }
            Message::Show => {
                self.visible = true;
                return self.update(Message::Refresh, endpoint);
            }
            Message::Kind(kind) if !self.busy => {
                self.kind = kind;
                self.query.clear();
                return self.update(Message::Refresh, endpoint);
            }
            Message::Query(query) if !self.busy => {
                self.query = query;
                return Task::none();
            }
            Message::Listed(generation, result) if generation == self.generation => {
                self.busy = false;
                match result {
                    Ok(inventory) => {
                        self.inventory = inventory;
                        self.error = None;
                    }
                    Err(error) => {
                        self.inventory = MemoryInventory::default();
                        self.error = Some(error);
                    }
                }
                return Task::none();
            }
            Message::Read(generation, result) | Message::Saved(generation, result)
                if generation == self.generation =>
            {
                self.busy = false;
                match result {
                    Ok(entry) => {
                        self.selected = Some(entry);
                        self.editor = None;
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
                return Task::none();
            }
            Message::Forgotten(generation, result) if generation == self.generation => {
                self.busy = false;
                match result {
                    Ok(value)
                        if value["forgotten"] == true
                            && value["conversations_preserved"] == true =>
                    {
                        return self.update(Message::Refresh, endpoint);
                    }
                    Ok(_) => self.error = Some(fl!("memory-unconfirmed")),
                    Err(error) => self.error = Some(error),
                }
                return Task::none();
            }
            Message::New if !self.busy => {
                self.editor = Some(Editor {
                    name: "NEW-NOTE.md".into(),
                    revision: "new".into(),
                    content: text_editor::Content::new(),
                });
                self.error = None;
                return Task::none();
            }
            Message::Edit if !self.busy => {
                if let Some(entry) = &self.selected {
                    if let MemoryReference::Note { name } = &entry.reference {
                        if entry.editable {
                            self.editor = Some(Editor {
                                name: name.clone(),
                                revision: entry.revision.clone(),
                                content: text_editor::Content::with_text(&entry.content),
                            });
                        }
                    }
                }
                return Task::none();
            }
            Message::Correction if !self.busy => {
                if let Some(entry) = &self.selected {
                    let stamp = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                        Ok(duration) => duration.as_millis(),
                        Err(error) => { self.error=Some(error.to_string()); return Task::none(); }
                    };
                    self.editor = Some(Editor {
                        name: format!("CORRECTION-{stamp}.md"),
                        revision: "new".into(),
                        content: text_editor::Content::with_text(&format!(
                            "{}\n\n",
                            fl!(
                                "memory-correction-note",
                                source = entry.source.as_str(),
                                revision = entry.revision.as_str()
                            )
                        )),
                    });
                }
                return Task::none();
            }
            Message::Name(name) if !self.busy => {
                if let Some(editor) = &mut self.editor {
                    if editor.revision == "new" {
                        editor.name = name;
                    }
                }
                return Task::none();
            }
            Message::Content(action) if !self.busy => {
                if let Some(editor) = &mut self.editor {
                    editor.content.perform(action);
                }
                return Task::none();
            }
            Message::CancelEdit => {
                self.editor = None;
                return Task::none();
            }
            Message::AskForget if !self.busy => {
                self.confirm = true;
                return Task::none();
            }
            Message::Keep => {
                self.confirm = false;
                return Task::none();
            }
            Message::Refresh | Message::Open(_) | Message::Save | Message::Forget if !self.busy => {
            }
            _ => return Task::none(),
        }
        let Some(endpoint) = endpoint else {
            self.error = Some(fl!("bridge-offline"));
            return Task::none();
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        match message {
            Message::Refresh => {
                self.selected = None;
                self.editor = None;
                self.confirm = false;
                if self.kind == MemoryKind::Conversations && self.query.trim().is_empty() {
                    self.inventory = MemoryInventory {
                        coverage: fl!("memory-search-interactions"),
                        ..Default::default()
                    };
                    return Task::none();
                }
                self.busy = true;
                task(
                    bridge::memory_request(
                        endpoint,
                        "inspect",
                        MemoryInspectRequest {
                            kind: self.kind,
                            query: self.query.clone(),
                            limit: 50,
                        },
                    ),
                    move |result| Message::Listed(generation, result),
                )
            }
            Message::Open(reference) => {
                self.busy = true;
                self.editor = None;
                self.confirm = false;
                task(
                    bridge::memory_request(endpoint, "read", MemoryReadRequest { reference }),
                    move |result| Message::Read(generation, result),
                )
            }
            Message::Save => {
                let Some(editor) = &self.editor else {
                    return Task::none();
                };
                self.busy = true;
                task(
                    bridge::memory_request(
                        endpoint,
                        "update",
                        MemoryUpdateRequest {
                            name: editor.name.clone(),
                            revision: editor.revision.clone(),
                            content: editor.content.text(),
                        },
                    ),
                    move |result| Message::Saved(generation, result),
                )
            }
            Message::Forget => {
                let Some(entry) = &self.selected else {
                    return Task::none();
                };
                if !self.confirm || !entry.deletable {
                    return Task::none();
                }
                self.busy = true;
                task(
                    bridge::memory_request(
                        endpoint,
                        "forget",
                        MemoryForgetRequest {
                            reference: entry.reference.clone(),
                            revision: entry.revision.clone(),
                            confirm: true,
                        },
                    ),
                    move |result| Message::Forgotten(generation, result),
                )
            }
            _ => Task::none(),
        }
    }
    pub fn view(&self) -> Element<'_, AppMessage> {
        let on = |message: Message| (!self.busy).then_some(AppMessage::Memory(message));
        let p = styles::active();

        let mut tabs_row = Row::new().spacing(2);
        for (kind, label) in [
            (MemoryKind::Notes, fl!("memory-notes")),
            (MemoryKind::Apps, fl!("memory-apps")),
            (MemoryKind::Conversations, fl!("chats")),
            (MemoryKind::Semantic, fl!("memory-index")),
        ] {
            let active = self.kind == kind;
            tabs_row = tabs_row.push(
                button::custom(text(label).size(12.5).font(medium()))
                    .padding([5, 12])
                    .class(theme::Button::Custom {
                        active: Box::new(move |_, t| {
                            let p = styles::palette(t);
                            let tc = if active { p.foreground } else { p.muted_foreground };
                            button::Style {
                                background: active.then_some(Background::Color(p.card)),
                                text_color: Some(tc),
                                icon_color: Some(tc),
                                border_radius: 6.0.into(),
                                ..Default::default()
                            }
                        }),
                        hovered: Box::new(move |_, t| {
                            let p = styles::palette(t);
                            button::Style {
                                background: Some(Background::Color(if active { p.card } else { p.accent })),
                                text_color: Some(p.foreground),
                                icon_color: Some(p.foreground),
                                border_radius: 6.0.into(),
                                ..Default::default()
                            }
                        }),
                        pressed: Box::new(|_, t| {
                            let p = styles::palette(t);
                            button::Style {
                                background: Some(Background::Color(p.card)),
                                text_color: Some(p.foreground),
                                icon_color: Some(p.foreground),
                                border_radius: 6.0.into(),
                                ..Default::default()
                            }
                        }),
                        disabled: Box::new(|t| {
                            let tc = styles::palette(t).muted_foreground;
                            button::Style {
                                text_color: Some(tc),
                                icon_color: Some(tc),
                                ..Default::default()
                            }
                        }),
                    })
                    .on_press_maybe(on(Message::Kind(kind))),
            );
        }

        let tab_bar = container(tabs_row).padding(3).class(theme::Container::custom(|t| {
            let p = styles::palette(t);
            cosmic::widget::container::Style {
                background: Some(Background::Color(p.secondary)),
                border: cosmic::iced::Border {
                    radius: 8.0.into(),
                    width: 1.0,
                    color: p.border,
                },
                ..Default::default()
            }
        }));

        let refresh_btn = button::custom(lucide(icons::REFRESH_CW, 14))
            .padding([7, 9])
            .class(styles::btn(Btn::Ghost))
            .on_press_maybe(on(Message::Refresh));

        let new_btn = button::custom(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(lucide(icons::PLUS, 14))
                .push(text(fl!("new")).size(13.0).font(medium())),
        )
        .padding([6, 13])
        .class(styles::btn(Btn::Primary))
        .on_press_maybe(on(Message::New));

        let mut header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text(fl!("memory-center")).size(20.0).font(semibold()))
            .push(widget::space::horizontal())
            .push(tab_bar)
            .push(refresh_btn);
        if self.kind == MemoryKind::Notes {
            header = header.push(new_btn);
        }

        let placeholder = match self.kind {
            MemoryKind::Notes => fl!("memory-search-notes"),
            MemoryKind::Apps => fl!("memory-search-apps"),
            MemoryKind::Conversations => fl!("memory-search-chats"),
            MemoryKind::Semantic => fl!("memory-search-index"),
        };
        let mut search = text_field(placeholder, &self.query).width(Length::Fill);
        if !self.busy {
            search = search
                .on_input(|value| AppMessage::Memory(Message::Query(value)))
                .on_submit(|_| AppMessage::Memory(Message::Refresh));
        }

        let mut content = Column::new()
            .spacing(18)
            .max_width(960)
            .push(header)
            .push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(search)
                    .push(sm_button(None, fl!("search"), Btn::Outline, on(Message::Refresh))),
            );

        if let Some(error) = &self.error {
            content = content.push(
                container(colored(error, 13.0, p.destructive))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                        background: Some(Background::Color(styles::alpha(p.destructive, 0.08))),
                        border: cosmic::iced::Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: styles::alpha(p.destructive, 0.25),
                        },
                        ..Default::default()
                    })),
            );
        }

        let mut list = Column::new().spacing(2).width(Length::Fill);
        for entry in &self.inventory.entries {
            let selected = self
                .selected
                .as_ref()
                .is_some_and(|s| s.reference == entry.reference);
            let time = entry
                .recorded_at_ms
                .map(crate::pages::locale)
                .unwrap_or_default();
            let (name, body) = titled(entry);
            let preview = single_line_preview(body.trim_start(), 110);
            let row = Column::new()
                .spacing(3)
                .push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(text(name).size(13.5).font(medium()).width(Length::Fill))
                        .push(muted(time, 11.5)),
                )
                .push(muted(preview, 12.5));
            list = list
                .push(
                    button::custom(row)
                        .width(Length::Fill)
                        .padding([10, 12])
                        .class(entry_style(selected))
                        .on_press_maybe(on(Message::Open(entry.reference.clone()))),
                )
                .push(hrule());
        }

        if self.inventory.entries.is_empty() && self.error.is_none() {
            let empty_msg = if self.kind == MemoryKind::Conversations && self.query.trim().is_empty() {
                fl!("memory-search-hint")
            } else {
                fl!("memory-empty")
            };
            let mut empty = Column::new()
                .spacing(10)
                .align_x(Alignment::Center)
                .push(lucide(icons::BRAIN, 22))
                .push(muted(empty_msg, 13.5));
            if self.kind == MemoryKind::Notes {
                empty = empty.push(
                    button::custom(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::PLUS, 13))
                            .push(text(fl!("memory-add")).size(12.5).font(medium())),
                    )
                    .padding([6, 12])
                    .class(styles::btn(Btn::Outline))
                    .on_press_maybe(on(Message::New)),
                );
            }
            list = list.push(
                container(empty)
                    .center_x(Length::Fill)
                    .padding([44, 16])
                    .width(Length::Fill),
            );
        }

        let has_pane = self.selected.is_some() || self.editor.is_some();
        if has_pane {
            let mut right = Column::new().spacing(12).width(Length::Fill);
            if let Some(editor) = &self.editor {
                let mut name = text_field(fl!("memory-title-placeholder"), &editor.name);
                if !self.busy && editor.revision == "new" {
                    name = name.on_input(|value| AppMessage::Memory(Message::Name(value)));
                }
                let card = Column::new()
                    .spacing(10)
                    .push(text(if editor.revision == "new" { fl!("memory-new") } else { fl!("memory-edit") }).size(15.0).font(semibold()))
                    .push(name)
                    .push(
                        widget::text_editor(&editor.content)
                            .height(Length::Fixed(240.0))
                            .padding([8, 12])
                            .size(13.5)
                            .class(cosmic::theme::iced::TextEditor::Custom(Box::new(styles::editor)))
                            .on_action(|action| AppMessage::Memory(Message::Content(action))),
                    )
                    .push(
                        Row::new()
                            .spacing(8)
                            .push(widget::space::horizontal())
                            .push(sm_button(None, fl!("cancel"), Btn::Ghost, on(Message::CancelEdit)))
                            .push(sm_button(None, fl!("save"), Btn::Primary, on(Message::Save))),
                    );
                right = right.push(
                    container(card)
                        .padding(16)
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::card)),
                );
            } else if let Some(entry) = &self.selected {
                let mut actions = Row::new().spacing(6).align_y(Alignment::Center);
                if entry.editable && matches!(entry.reference, MemoryReference::Note { .. }) {
                    actions = actions.push(sm_button(Some(icons::PENCIL), fl!("edit"), Btn::Outline, on(Message::Edit)));
                }
                if !entry.editable {
                    actions = actions.push(sm_button(Some(icons::PLUS), fl!("memory-add-note"), Btn::Outline, on(Message::Correction)));
                }
                if entry.deletable {
                    actions = actions.push(
                        button::custom(lucide(icons::TRASH_2, 14))
                            .padding([6, 8])
                            .class(styles::btn(Btn::Ghost))
                            .on_press_maybe(on(Message::AskForget)),
                    );
                }

                let mut card = Column::new()
                    .spacing(12)
                    .push(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(text(titled(entry).0).size(15.0).font(semibold()).width(Length::Fill))
                            .push(actions),
                    )
                    .push(hrule())
                    .push(text(titled(entry).1.trim_start()).size(13.5));

                if self.confirm {
                    card = card.push(hrule()).push(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(muted(fl!("memory-remove-question"), 12.5).width(Length::Fill))
                            .push(sm_button(None, fl!("cancel"), Btn::Ghost, Some(AppMessage::Memory(Message::Keep))))
                            .push(sm_button(None, fl!("delete"), Btn::Destructive, on(Message::Forget))),
                    );
                }
                right = right.push(
                    container(card)
                        .padding(16)
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::card)),
                );
            }
            content = content.push(
                Row::new()
                    .spacing(20)
                    .align_y(Alignment::Start)
                    .push(list)
                    .push(right),
            );
        } else {
            content = content.push(list);
        }

        scrollable(
            container(content)
                .padding([24, 28])
                .center_x(Length::Fill)
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }
}

/// The name and text to show for an entry. The note of a Workspace carries the
/// Workspace's name in its first line; its file name is only an ID.
fn titled(entry: &MemoryEntry) -> (&str, &str) {
    entry
        .content
        .strip_prefix("# Workspace: ")
        .filter(|_| entry.source.contains("WORKSPACE-"))
        .and_then(|content| content.split_once('\n'))
        .unwrap_or((&entry.source, &entry.content))
}

fn single_line_preview(s: &str, max: usize) -> String {
    let flat = s.replace('\n', " ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn entry_style(selected: bool) -> theme::Button {
    let style = move |t: &cosmic::Theme, hovered: bool| {
        let p = styles::palette(t);
        button::Style {
            background: if selected {
                Some(Background::Color(styles::alpha(p.ring, if p.dark { 0.16 } else { 0.08 })))
            } else if hovered {
                Some(Background::Color(p.accent))
            } else {
                None
            },
            border_radius: 8.0.into(),
            text_color: Some(p.foreground),
            icon_color: Some(p.foreground),
            ..button::Style::new()
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, t| style(t, false)),
        disabled: Box::new(move |t| style(t, false)),
        hovered: Box::new(move |_, t| style(t, true)),
        pressed: Box::new(move |_, t| style(t, true)),
    }
}
#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/memory_center.rs"));
}
