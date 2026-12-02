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

use crate::pages::{hrule, page_header, sm_button, text_field};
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
                            "User correction for {}\nOriginal revision: {}\n\n",
                            entry.source, entry.revision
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
        let mut content = Column::new().spacing(16).push(page_header(
            "Memory",
            Some("Owner-scoped remembered data, not system authority or proof of current state."),
            Some(sm_button(None, "Refresh memory", Btn::Outline, on(Message::Refresh))),
        ));
        let mut tabs = Row::new().spacing(8);
        for (kind, label) in [
            (MemoryKind::Notes, "Notes: user, system understanding and Agent experience"),
            (MemoryKind::Apps, "App-reported memory"),
            (MemoryKind::Conversations, "Recorded interactions"),
            (MemoryKind::Semantic, "Derived semantic index"),
        ] {
            tabs = tabs.push(sm_button(None, label, if self.kind == kind { Btn::Secondary } else { Btn::Outline }, on(Message::Kind(kind))));
        }
        let mut search = text_field("Search remembered text or source...", &self.query).width(Length::Fill);
        if !self.busy {
            search = search.on_input(|value| AppMessage::Memory(Message::Query(value))).on_submit(|_| AppMessage::Memory(Message::Refresh));
        }
        let mut coverage = self.inventory.coverage.clone();
        if self.inventory.has_more {
            coverage.push_str(" More matches exist; refine the query.");
        }
        content = content
            .push(tabs)
            .push(Row::new().spacing(8).align_y(Alignment::Center).push(search).push(sm_button(None, "Search", Btn::Primary, on(Message::Refresh))))
            .push(if coverage.is_empty() { Element::from(widget::Space::new().height(0)) } else { muted(coverage, 12.0).into() });
        let gap = if self.inventory.coverage.is_empty() { 16 } else { 0 };
        if let Some(error) = &self.error {
            content = content.push(container(colored(format!("{error} No edit was retried. Refresh before deciding again."), 14.0, p.destructive)).padding([gap, 0, 0, 0]));
        }
        let mut left = Column::new().spacing(8).width(Length::Fill);
        if self.kind == MemoryKind::Notes {
            left = left.push(
                button::custom(container(text("New memory note").size(14.0).font(medium())).center(Length::Fill))
                    .width(Length::Fill)
                    .height(Length::Fixed(36.0))
                    .class(styles::btn(Btn::Outline))
                    .on_press_maybe(on(Message::New)),
            );
        }
        for entry in &self.inventory.entries {
            let selected = self.selected.as_ref().is_some_and(|s| s.reference == entry.reference);
            let time = entry.recorded_at_ms.map_or_else(|| "Time unavailable".to_string(), crate::pages::locale);
            let body = Column::new()
                .push(text(&entry.source).size(14.0).font(medium()))
                .push(muted(format!("{} · {time}", entry.category), 11.0))
                .push(container(text(&entry.content).size(12.0)).padding([4, 0, 0, 0]));
            left = left.push(
                button::custom(body)
                    .width(Length::Fill)
                    .padding(12)
                    .class(entry_style(selected))
                    .on_press_maybe(on(Message::Open(entry.reference.clone()))),
            );
        }
        if self.inventory.entries.is_empty() && self.error.is_none() {
            left = left.push(muted("No remembered entries in this bounded view.", 14.0));
        }
        let mut right = Column::new().spacing(12).width(Length::Fill);
        if let Some(entry) = &self.selected {
            let mut card = Column::new()
                .spacing(8)
                .push(text(&entry.source).size(14.0).font(semibold()))
                .push(muted(&entry.provenance, 12.0))
                .push(muted(format!("Source revision: {}", entry.revision), 11.0))
                .push(text(&entry.content).size(12.0));
            let mut actions = Row::new().spacing(8);
            if entry.editable && matches!(entry.reference, MemoryReference::Note { .. }) {
                actions = actions.push(sm_button(None, "Edit memory note", Btn::Primary, on(Message::Edit)));
            }
            if !entry.editable {
                actions = actions.push(sm_button(None, "Add owner correction", Btn::Outline, on(Message::Correction)));
            }
            if entry.deletable {
                actions = actions.push(sm_button(None, "Forget learned entry", Btn::Outline, on(Message::AskForget)));
            }
            card = card.push(actions);
            if self.confirm {
                card = card.push(hrule()).push(
                    Column::new()
                        .spacing(8)
                        .push(text("Forget this exact learned source? Conversation and execution evidence will be preserved. This does not undo any OS/App effects.").size(12.0))
                        .push(
                            Row::new()
                                .spacing(8)
                                .push(sm_button(None, "Confirm forget", Btn::Destructive, on(Message::Forget)))
                                .push(sm_button(None, "Keep entry", Btn::Outline, Some(AppMessage::Memory(Message::Keep)))),
                        ),
                );
            }
            right = right.push(container(card).padding(12).width(Length::Fill).class(theme::Container::custom(styles::card)));
        }
        if let Some(editor) = &self.editor {
            let mut name = text_field("", &editor.name);
            if !self.busy && editor.revision == "new" {
                name = name.on_input(|value| AppMessage::Memory(Message::Name(value)));
            }
            let card = Column::new()
                .spacing(8)
                .push(muted("Owner/Agent note only. This cannot change system policy, capabilities or another source's provenance.", 12.0))
                .push(Column::new().spacing(4).push(text("Memory note name").size(12.0)).push(name))
                .push(
                    Column::new().spacing(4).push(text("Memory note content").size(12.0)).push(
                        widget::text_editor(&editor.content)
                            .height(Length::Fixed(264.0))
                            .padding([8, 12])
                            .size(14.0)
                            .class(cosmic::theme::iced::TextEditor::Custom(Box::new(styles::editor)))
                            .on_action(|action| AppMessage::Memory(Message::Content(action))),
                    ),
                )
                .push(
                    Row::new()
                        .spacing(8)
                        .push(sm_button(None, "Save memory note", Btn::Primary, on(Message::Save)))
                        .push(sm_button(None, "Cancel edit", Btn::Outline, on(Message::CancelEdit))),
                );
            right = right.push(container(card).padding(12).width(Length::Fill).class(theme::Container::custom(styles::card)));
        }
        content = content.push(Row::new().spacing(12).push(left).push(right));
        scrollable(container(content).padding(24).width(Length::Fill)).height(Length::Fill).into()
    }
}

fn entry_style(selected: bool) -> theme::Button {
    let style = move |t: &cosmic::Theme, hovered: bool| {
        let p = styles::palette(t);
        button::Style {
            background: (selected || hovered).then(|| Background::Color(p.secondary)),
            border_radius: 4.0.into(),
            border_width: 1.0,
            border_color: p.border,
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
