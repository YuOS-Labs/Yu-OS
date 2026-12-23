//! Workspaces: the sidebar folders' records, the Workspace page and its dialogs.

use std::collections::HashMap;

use crate::icons::{self, lucide};
use crate::pages::{hrule, md_button, text_field};
use crate::styles::{self, Btn};
use crate::views::{colored, icon_button, medium, muted, semibold};
use crate::{Message as AppMessage, fl};
use cosmic::{
    Element,
    iced::{Alignment, Background, Color, Length, widget::text_editor},
    theme,
    widget::{self, Column, Row, button, container, scrollable, text},
};
use yuos_agent_protocol::{MemoryEntry, MemoryUpdateRequest, workspaces::*};

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/workspaces.rs"
    ));
}

pub(crate) static DIALOG_NAME_ID: std::sync::LazyLock<widget::Id> =
    std::sync::LazyLock::new(|| widget::Id::new("workspace-dialog-name"));

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Chats,
    Files,
    Memory,
    Instructions,
}

#[derive(Debug, Clone)]
pub enum Dialog {
    Create { name: String, folder: Option<String> },
    Rename { id: String, name: String },
    Delete { id: String },
}

#[derive(Debug, Clone)]
pub enum Message {
    Show,
    Close,
    Refresh,
    Listed(Result<WorkspaceList, String>),
    Select(String),
    Tab(Tab),
    Open(Dialog),
    Dismiss,
    DialogName(String),
    DropFolder,
    Confirm,
    TagPath(String),
    PickTag(bool),
    Tag,
    RemoveTag(String),
    RemoveObject(String),
    Note(String),
    AddNote,
    ForgetNote(String),
    ForgetLearned(usize),
    Instructions(text_editor::Action),
    SaveInstructions,
    FileChosen(u64, Result<Option<String>, String>),
    Fetched(u64, Result<Box<Response>, String>),
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Get(String),
    Control(WorkspaceAction),
    Learned(MemoryUpdateRequest),
}

pub(crate) struct Request {
    pub generation: u64,
    pub action: Action,
}

/// Titles of the owner's notes by id; a Workspace itself only holds their ids.
pub(crate) type NoteTitles = HashMap<String, String>;

pub(crate) const NOTES_APP: &str = "yuos-notes";

#[derive(Debug, Clone)]
pub enum Response {
    /// A Workspace with the note of what the Agent learned in its chats.
    Opened(WorkspaceView, Option<MemoryEntry>, NoteTitles),
    View(WorkspaceView),
    Learned(MemoryEntry),
}

/// The owner note that collects what the Agent learned in one Workspace.
pub(crate) fn learned_note(id: &str) -> String {
    format!("WORKSPACE-{id}.md")
}

/// Line index, fact and date of every learned fact in a Workspace note.
fn learned_facts(note: &str) -> impl Iterator<Item = (usize, &str, &str)> {
    note.lines().enumerate().filter_map(|(index, line)| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let fact = line.strip_prefix("- ").unwrap_or(line);
        let fact = fact
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .map_or(fact, |(_, rest)| rest);
        let (fact, metadata) = fact.split_once(" _(").unwrap_or((fact, ""));
        let date = metadata
            .strip_prefix("observed_at=")
            .unwrap_or(metadata)
            .get(..10)
            .filter(|date| date.starts_with(|c: char| c.is_ascii_digit()))
            .unwrap_or_default();
        Some((index, fact, date))
    })
}

fn basename(path: &str) -> &str {
    path.rsplit('/').find(|part| !part.is_empty()).unwrap_or(path)
}

#[derive(Default)]
pub(crate) struct Workspaces {
    visible: bool,
    generation: u64,
    busy: bool,
    error: Option<String>,
    records: Vec<Workspace>,
    selected: Option<String>,
    view: Option<WorkspaceView>,
    tab: Tab,
    dialog: Option<Dialog>,
    confirming: bool,
    archived: Option<String>,
    tag_path: String,
    pending_share: Vec<String>,
    offered: bool,
    tagging_offered: bool,
    note: String,
    learned: Option<MemoryEntry>,
    note_titles: NoteTitles,
    instructions: text_editor::Content,
    dirty: bool,
}

impl Workspaces {
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    /// The Workspace whose page is open.
    pub(crate) fn home(&self) -> Option<&Workspace> {
        self.selected
            .as_deref()
            .filter(|_| self.visible)
            .and_then(|id| self.get(id))
    }

    pub(crate) fn records(&self) -> &[Workspace] {
        &self.records
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Workspace> {
        self.view
            .as_ref()
            .map(|view| &view.workspace)
            .filter(|workspace| workspace.id == id)
            .or_else(|| self.records.iter().find(|record| record.id == id))
    }

    pub(crate) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// The Workspace just archived, whose chats go to the archive with it.
    pub(crate) fn take_archived(&mut self) -> Option<String> {
        self.archived.take()
    }

    /// Pre-fill the sharing form with paths an App suggested. Nothing is shared
    /// until the owner selects a Workspace and presses Add.
    pub(crate) fn offer_share(&mut self, paths: Vec<String>) {
        let mut paths = paths.into_iter();
        self.tag_path = paths.next().unwrap_or_default();
        self.pending_share = paths.collect();
        self.offered = true;
        self.tagging_offered = false;
        self.error = None;
    }

    pub(crate) fn hide(&mut self) {
        self.visible = false;
        self.offered = false;
        self.pending_share.clear();
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
        self.confirming = false;
    }

    fn open(&mut self, id: String) {
        self.visible = true;
        if self.selected.as_ref() != Some(&id) {
            self.view = None;
            self.learned = None;
            self.note.clear();
            self.instructions = text_editor::Content::new();
            self.dirty = false;
            self.selected = Some(id);
        }
        self.tab = if self.offered { Tab::Files } else { Tab::Chats };
    }

    fn set_records(&mut self, records: impl IntoIterator<Item = Workspace>) {
        self.records = records
            .into_iter()
            .filter(|record| record.state == WorkspaceState::Active)
            .collect();
        self.records.sort_by_key(|record| record.name.to_lowercase());
    }

    fn store(&mut self, view: WorkspaceView) {
        let mut records = std::mem::take(&mut self.records);
        records.retain(|record| record.id != view.workspace.id);
        records.push(view.workspace.clone());
        self.set_records(records);
        if self.selected.as_ref() != Some(&view.workspace.id) {
            return;
        }
        if self.dirty && self.instructions.text().trim() == view.workspace.context.trim() {
            self.dirty = false;
        }
        if view.notes.iter().any(|note| note.content == self.note.trim()) {
            self.note.clear();
        }
        self.view = Some(view);
    }

    fn request(&mut self, action: Action, connected: bool) -> Option<Request> {
        if self.busy && !matches!(action, Action::Get(_)) {
            return None;
        }
        if !connected {
            self.error = Some(fl!("bridge-offline"));
            return None;
        }
        if let Action::Control(action) = &action
            && let Err(error) = action.validate()
        {
            self.error = Some(error);
            return None;
        }
        self.confirming = self.dialog.is_some() && matches!(action, Action::Control(_));
        self.tagging_offered = self.offered
            && matches!(
                action,
                Action::Control(WorkspaceAction::Tag { .. } | WorkspaceAction::AttachObject { .. })
            );
        self.busy = true;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        Some(Request {
            generation: self.generation,
            action,
        })
    }

    pub(crate) fn update(&mut self, message: Message, connected: bool) -> Option<Request> {
        match message {
            Message::Show => {
                self.visible = true;
                self.selected = None;
                self.view = None;
                self.error = None;
            }
            Message::Close => self.hide(),
            Message::Refresh => {
                self.error = None;
                let id = self.selected.clone()?;
                return self.request(Action::Get(id), connected);
            }
            Message::Listed(Ok(list)) => {
                self.set_records(list.workspaces);
                if self.visible && self.selected.is_none() {
                    self.error = None;
                }
                let view = self.view.as_ref().filter(|_| self.visible && !self.busy)?;
                let changed = self.records.iter().any(|record| {
                    record.id == view.workspace.id && record.revision > view.workspace.revision
                });
                if changed {
                    return self.update(Message::Refresh, connected);
                }
            }
            Message::Listed(Err(error)) => {
                if self.visible && self.selected.is_none() {
                    self.error = Some(error);
                }
            }
            Message::Select(id) => {
                self.open(id.clone());
                return self.request(Action::Get(id), connected);
            }
            Message::Tab(tab) => self.tab = tab,
            Message::Open(dialog) => {
                self.dialog = Some(dialog);
                self.error = None;
            }
            Message::Dismiss if self.confirming => {}
            Message::Dismiss => {
                self.dialog = None;
                self.error = None;
            }
            Message::DialogName(value) => {
                if let Some(Dialog::Create { name, .. } | Dialog::Rename { name, .. }) =
                    &mut self.dialog
                {
                    *name = value;
                }
            }
            Message::DropFolder => {
                if let Some(Dialog::Create { folder, .. }) = &mut self.dialog {
                    *folder = None;
                }
            }
            Message::TagPath(value) => self.tag_path = value,
            Message::Note(value) => self.note = value,
            Message::Instructions(action) => {
                self.dirty |= action.is_edit();
                self.instructions.perform(action);
            }
            Message::FileChosen(generation, result) if generation == self.generation => {
                self.busy = false;
                match result {
                    Ok(Some(path)) => {
                        if let Some(Dialog::Create { folder, .. }) = &mut self.dialog {
                            *folder = Some(path);
                        } else {
                            self.tag_path = path;
                            return self.update(Message::Tag, connected);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            Message::Fetched(generation, result) if generation == self.generation => {
                self.busy = false;
                let confirmed = std::mem::take(&mut self.confirming);
                let tagged = std::mem::take(&mut self.tagging_offered);
                match result {
                    Ok(response) => match *response {
                        Response::Opened(view, learned, note_titles) => {
                            if !self.dirty {
                                self.instructions =
                                    text_editor::Content::with_text(&view.workspace.context);
                            }
                            self.learned = learned;
                            self.note_titles = note_titles;
                            self.store(view);
                        }
                        Response::Learned(entry) => self.learned = Some(entry),
                        Response::View(view) => {
                            if tagged {
                                if self.pending_share.is_empty() {
                                    self.offered = false;
                                } else {
                                    self.tag_path = self.pending_share.remove(0);
                                }
                            }
                            let dialog = confirmed.then(|| self.dialog.take()).flatten();
                            return self.settle(dialog, view, connected);
                        }
                    },
                    Err(error) => self.error = Some(error),
                }
            }
            Message::PickTag(_) | Message::FileChosen(..) | Message::Fetched(..) => {}
            message => {
                let action = self.mutation(message)?;
                return self.request(action, connected);
            }
        }
        None
    }

    fn settle(
        &mut self,
        dialog: Option<Dialog>,
        view: WorkspaceView,
        connected: bool,
    ) -> Option<Request> {
        match dialog {
            Some(Dialog::Create { folder, .. }) => {
                self.open(view.workspace.id.clone());
                self.store(view);
                self.tag_path = folder?;
                self.update(Message::Tag, connected)
            }
            Some(Dialog::Delete { id }) => {
                self.records.retain(|record| record.id != id);
                if self.selected.as_ref() == Some(&id) {
                    self.hide();
                    self.selected = None;
                    self.view = None;
                }
                self.archived = Some(id);
                None
            }
            _ => {
                self.store(view);
                None
            }
        }
    }

    fn mutation(&mut self, message: Message) -> Option<Action> {
        if let Message::Confirm = message {
            return Some(Action::Control(match self.dialog.as_ref()? {
                Dialog::Create { name, .. } => WorkspaceAction::Create {
                    draft: WorkspaceDraft {
                        name: name.trim().into(),
                        description: String::new(),
                        context: String::new(),
                    },
                },
                Dialog::Rename { id, name } => {
                    let workspace = self.get(id)?;
                    WorkspaceAction::Update {
                        id: id.clone(),
                        expected_revision: workspace.revision,
                        draft: WorkspaceDraft {
                            name: name.trim().into(),
                            description: workspace.description.clone(),
                            context: workspace.context.clone(),
                        },
                    }
                }
                Dialog::Delete { id } => WorkspaceAction::Archive {
                    id: id.clone(),
                    expected_revision: self.get(id)?.revision,
                    archived: true,
                },
            }));
        }
        let workspace = &self.view.as_ref()?.workspace;
        let id = workspace.id.clone();
        let expected_revision = workspace.revision;
        Some(Action::Control(match message {
            Message::Tag if self.tag_path.starts_with("app://") => {
                match WorkspaceObjectRef::parse_uri(&self.tag_path) {
                    Ok(object) => WorkspaceAction::AttachObject {
                        id,
                        expected_revision,
                        object,
                    },
                    Err(error) => {
                        self.error = Some(error);
                        return None;
                    }
                }
            }
            Message::Tag => WorkspaceAction::Tag {
                id,
                expected_revision,
                path: self.tag_path.clone(),
                kind: None,
            },
            Message::RemoveTag(tag_id) => WorkspaceAction::Untag {
                id,
                expected_revision,
                tag_id,
            },
            Message::RemoveObject(member_id) => WorkspaceAction::DetachObject {
                id,
                expected_revision,
                member_id,
            },
            Message::AddNote => {
                let content = self.note.trim();
                WorkspaceAction::PutNote {
                    id,
                    expected_revision,
                    note_id: None,
                    note: NoteDraft {
                        title: content.chars().take(60).collect(),
                        content: content.into(),
                    },
                }
            }
            Message::ForgetNote(note_id) => WorkspaceAction::ForgetNote {
                id,
                expected_revision,
                note_id,
            },
            Message::ForgetLearned(index) => {
                let entry = self.learned.as_ref()?;
                let mut content = String::new();
                for (_, line) in entry.content.lines().enumerate().filter(|(i, _)| *i != index) {
                    content.push_str(line);
                    content.push('\n');
                }
                return Some(Action::Learned(MemoryUpdateRequest {
                    name: learned_note(&id),
                    revision: entry.revision.clone(),
                    content,
                }));
            }
            Message::SaveInstructions => WorkspaceAction::Update {
                id,
                expected_revision,
                draft: WorkspaceDraft {
                    name: workspace.name.clone(),
                    description: workspace.description.clone(),
                    context: self.instructions.text().trim().into(),
                },
            },
            _ => return None,
        }))
    }

    pub(crate) fn pick(&mut self, folder: bool) -> cosmic::app::Task<AppMessage> {
        if self.busy {
            return cosmic::app::Task::none();
        }
        self.busy = true;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        cosmic::app::Task::perform(
            async move {
                let dialog =
                    cosmic::dialog::file_chooser::open::Dialog::new().title(fl!("spaces-tag"));
                let response = if folder {
                    dialog.open_folder().await
                } else {
                    dialog.open_file().await
                };
                match response {
                    Ok(response) => response
                        .url()
                        .to_file_path()
                        .map_err(|_| fl!("spaces-path-error"))?
                        .into_os_string()
                        .into_string()
                        .map(Some)
                        .map_err(|_| fl!("spaces-path-error")),
                    Err(cosmic::dialog::file_chooser::Error::Cancelled) => Ok(None),
                    Err(error) => Err(error.to_string()),
                }
            },
            move |result| {
                cosmic::Action::App(AppMessage::Workspaces(Message::FileChosen(
                    generation, result,
                )))
            },
        )
    }

    fn send(&self, message: Message) -> Option<AppMessage> {
        (!self.busy).then_some(AppMessage::Workspaces(message))
    }

    /// Every Workspace, for choosing one when an App suggested files to share.
    pub(crate) fn list_view(&self) -> Element<'_, AppMessage> {
        let mut page = Column::new().spacing(16).push(
            Row::new()
                .push(text("Workspaces").size(24.0).font(semibold()).width(Length::Fill))
                .push(md_button(
                    Some(icons::PLUS),
                    "New workspace",
                    Btn::Outline,
                    Some(AppMessage::Workspaces(Message::Open(Dialog::Create {
                        name: String::new(),
                        folder: None,
                    }))),
                ))
                .align_y(Alignment::Center),
        );
        if self.offered {
            page = page.push(muted(
                fl!("spaces-share-offered", path = self.tag_path.clone()),
                14.0,
            ));
        }
        if let Some(error) = &self.error {
            page = page.push(self.error_banner(error));
        }
        let mut rows = Column::new();
        for (index, record) in self.records.iter().enumerate() {
            if index > 0 {
                rows = rows.push(hrule());
            }
            rows = rows.push(
                button::custom(
                    container(
                        Row::new()
                            .push(lucide(icons::FOLDER, 16))
                            .push(text(&record.name).size(14.0))
                            .spacing(10)
                            .align_y(Alignment::Center),
                    )
                    .center_y(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fixed(44.0))
                .padding([0, 8])
                .class(styles::btn(Btn::Ghost))
                .on_press(AppMessage::Workspaces(Message::Select(record.id.clone()))),
            );
        }
        page_frame(page.push(rows).padding([0, 20]))
    }

    /// One Workspace: a composer that starts chats in it, then what it holds.
    pub(crate) fn home_view<'a>(
        &'a self,
        workspace: &'a Workspace,
        composer: Element<'a, AppMessage>,
        chats: Element<'a, AppMessage>,
    ) -> Element<'a, AppMessage> {
        let title = Row::new()
            .push(lucide(icons::FOLDER, 24))
            .push(text(&workspace.name).size(24.0).font(semibold()))
            .spacing(12)
            .align_y(Alignment::Center);

        let mut tabs = Row::new().spacing(20);
        for (tab, label) in [
            (Tab::Chats, "Chats"),
            (Tab::Files, "Files"),
            (Tab::Memory, "Memory"),
            (Tab::Instructions, "Instructions"),
        ] {
            tabs = tabs.push(tab_button(label, self.tab == tab, Message::Tab(tab)));
        }

        let body = match (self.tab, &self.view) {
            (Tab::Chats, _) => chats,
            (Tab::Files, Some(view)) => self.files_view(view),
            (Tab::Memory, Some(view)) => self.memory_view(view),
            (Tab::Instructions, Some(_)) => self.instructions_view(),
            _ => widget::Space::new().into(),
        };
        let mut content = Column::new()
            .push(container(title).padding([0, 20, 14, 20]))
            .push(composer)
            .push(container(Column::new().push(tabs).push(hrule())).padding([8, 20, 0, 20]));
        if let Some(error) = self.error.as_ref().filter(|_| self.dialog.is_none()) {
            content = content.push(container(self.error_banner(error)).padding([12, 20, 0, 20]));
        }
        page_frame(content.push(container(body).padding([12, 20])))
    }

    fn files_view<'a>(&'a self, view: &'a WorkspaceView) -> Element<'a, AppMessage> {
        let mut rows = Column::new();
        if self.offered {
            rows = rows.push(
                Row::new()
                    .push(
                        text_field("", &self.tag_path)
                            .width(Length::Fill)
                            .on_input(|value| AppMessage::Workspaces(Message::TagPath(value))),
                    )
                    .push(md_button(None, "Add", Btn::Primary, self.send(Message::Tag)))
                    .spacing(8)
                    .align_y(Alignment::Center),
            );
            if !self.pending_share.is_empty() {
                rows = rows.push(
                    container(muted(
                        fl!("spaces-share-waiting", count = self.pending_share.len()),
                        12.0,
                    ))
                    .padding([6, 0]),
                );
            }
        } else {
            rows = rows.push(
                Row::new()
                    .push(md_button(
                        Some(icons::PLUS),
                        "Add file",
                        Btn::Outline,
                        self.send(Message::PickTag(false)),
                    ))
                    .push(md_button(
                        Some(icons::PLUS),
                        "Add folder",
                        Btn::Outline,
                        self.send(Message::PickTag(true)),
                    ))
                    .spacing(8),
            );
        }
        rows = rows.push(widget::Space::new().height(Length::Fixed(8.0)));
        let files = view.tags.iter().map(|tag| {
            let icon = match tag.kind {
                ResourceKind::Directory => icons::FOLDER,
                ResourceKind::File => icons::FILE_TEXT,
            };
            let remove = self.send(Message::RemoveTag(tag.id.clone()));
            file_row(icon, basename(&tag.path), &tag.path, remove)
        });
        let objects = view.objects.iter().map(|member| {
            let remove = self.send(Message::RemoveObject(member.id.clone()));
            let (name, detail) = if member.object.app_id == NOTES_APP {
                let title = self.note_titles.get(&member.object.object_id);
                (title.map_or("Note", String::as_str), "Notes")
            } else {
                (member.object.object_id.as_str(), member.object.app_id.as_str())
            };
            file_row(icons::FILE_TEXT, name, detail, remove)
        });
        for (index, row) in files.chain(objects).enumerate() {
            if index > 0 {
                rows = rows.push(hrule());
            }
            rows = rows.push(row);
        }
        rows.into()
    }

    fn memory_view<'a>(&'a self, view: &'a WorkspaceView) -> Element<'a, AppMessage> {
        let mut add = text_field("Add something to remember", &self.note)
            .width(Length::Fill)
            .on_input(|value| AppMessage::Workspaces(Message::Note(value)));
        if !self.note.trim().is_empty() && !self.busy {
            add = add.on_submit(|_| AppMessage::Workspaces(Message::AddNote));
        }
        let mut rows = Column::new()
            .push(add)
            .push(widget::Space::new().height(Length::Fixed(8.0)));
        let notes = view.notes.iter().map(|note| {
            let content = if note.content.starts_with(&note.title) {
                text(&note.content)
            } else {
                text(format!("{}\n{}", note.title, note.content))
            };
            let date = note.updated_at.get(..10).unwrap_or_default();
            memory_row(content, date, self.send(Message::ForgetNote(note.id.clone())))
        });
        let learned = self
            .learned
            .iter()
            .flat_map(|entry| learned_facts(&entry.content))
            .map(|(index, fact, date)| {
                memory_row(text(fact), date, self.send(Message::ForgetLearned(index)))
            });
        for (index, row) in notes.chain(learned).enumerate() {
            if index > 0 {
                rows = rows.push(hrule());
            }
            rows = rows.push(row);
        }
        rows.into()
    }

    fn instructions_view(&self) -> Element<'_, AppMessage> {
        let editor = widget::text_editor(&self.instructions)
            .placeholder("How should Yu work in this workspace?")
            .min_height(160.0)
            .padding([10, 12])
            .size(14.0)
            .class(cosmic::theme::iced::TextEditor::Custom(Box::new(styles::editor)))
            .on_action(|action| AppMessage::Workspaces(Message::Instructions(action)));
        Column::new()
            .push(editor)
            .push(
                Row::new().push(widget::space::horizontal()).push(md_button(
                    None,
                    "Save",
                    Btn::Primary,
                    self.dirty.then(|| self.send(Message::SaveInstructions)).flatten(),
                )),
            )
            .spacing(12)
            .into()
    }

    fn error_banner<'a>(&'a self, error: &'a str) -> Element<'a, AppMessage> {
        let p = styles::active();
        container(
            Row::new()
                .push(colored(error, 13.0, p.destructive).width(Length::Fill))
                .push(icon_button(
                    icons::REFRESH_CW,
                    14,
                    28.0,
                    Btn::Ghost,
                    self.send(Message::Refresh),
                ))
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .padding([4, 8, 4, 12])
        .width(Length::Fill)
        .class(theme::Container::custom(|theme| {
            let p = styles::palette(theme);
            crate::pages::boxed(
                Some(styles::alpha(p.destructive, 0.08)),
                p.destructive,
                Some(styles::alpha(p.destructive, 0.25)),
                8.0,
            )
        }))
        .into()
    }

    fn name_field<'a>(&'a self, value: &'a str) -> Element<'a, AppMessage> {
        let mut field = text_field("Name", value)
            .id(DIALOG_NAME_ID.clone())
            .width(Length::Fill)
            .on_input(|value| AppMessage::Workspaces(Message::DialogName(value)));
        if !value.trim().is_empty() && !self.busy {
            field = field.on_submit(|_| AppMessage::Workspaces(Message::Confirm));
        }
        field.into()
    }

    pub(crate) fn dialog_view(&self) -> Option<Element<'_, AppMessage>> {
        let name_of = |id: &str| self.get(id).map(|w| w.name.as_str()).unwrap_or_default();
        let (title, mut body, confirm, kind, ready) = match self.dialog.as_ref()? {
            Dialog::Create { name, folder } => {
                let mut body = Column::new().spacing(12).push(self.name_field(name));
                if let Some(folder) = folder {
                    body = body.push(
                        Row::new()
                            .push(lucide(icons::FOLDER, 16))
                            .push(text(basename(folder)).size(14.0).width(Length::Fill))
                            .push(icon_button(
                                icons::X,
                                14,
                                28.0,
                                Btn::Ghost,
                                self.send(Message::DropFolder),
                            ))
                            .spacing(8)
                            .align_y(Alignment::Center),
                    );
                } else if !self.offered {
                    body = body.push(md_button(
                        Some(icons::FOLDER),
                        "Add folder",
                        Btn::Outline,
                        self.send(Message::PickTag(true)),
                    ));
                }
                (
                    "New workspace".to_string(),
                    body,
                    "Create",
                    Btn::Primary,
                    !name.trim().is_empty(),
                )
            }
            Dialog::Rename { name, .. } => (
                "Rename workspace".to_string(),
                Column::new().spacing(12).push(self.name_field(name)),
                "Save",
                Btn::Primary,
                !name.trim().is_empty(),
            ),
            Dialog::Delete { id } => (
                format!("Delete {}?", name_of(id)),
                Column::new()
                    .spacing(12)
                    .push(muted(fl!("spaces-delete-evidence"), 14.0)),
                "Delete",
                Btn::Destructive,
                true,
            ),
        };
        if let Some(error) = &self.error {
            body = body.push(colored(error, 13.0, styles::active().destructive));
        }
        Some(
            container(
                Column::new()
                    .push(text(title).size(16.0).font(semibold()))
                    .push(body)
                    .push(
                        Row::new()
                            .push(widget::space::horizontal())
                            .push(md_button(
                                None,
                                "Cancel",
                                Btn::Ghost,
                                (!self.confirming).then_some(AppMessage::Workspaces(Message::Dismiss)),
                            ))
                            .push(md_button(
                                None,
                                confirm,
                                kind,
                                ready.then(|| self.send(Message::Confirm)).flatten(),
                            ))
                            .spacing(8),
                    )
                    .spacing(16),
            )
            .padding(20)
            .width(Length::Fixed(400.0))
            .class(theme::Container::custom(styles::card))
            .into(),
        )
    }
}

fn page_frame(content: Column<'_, AppMessage, cosmic::Theme>) -> Element<'_, AppMessage> {
    scrollable(
        container(content.width(Length::Fill).max_width(crate::views::CONTENT_WIDTH + 40.0))
            .padding([48, 0, 24, 0])
            .center_x(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}

fn tab_button(label: &'static str, active: bool, message: Message) -> Element<'static, AppMessage> {
    let color = move |theme: &cosmic::Theme| {
        let p = styles::palette(theme);
        if active { p.foreground } else { p.muted_foreground }
    };
    let style = move |theme: &cosmic::Theme| button::Style {
        text_color: Some(color(theme)),
        ..Default::default()
    };
    Column::new()
        .push(
            button::custom(text(label).size(14.0).font(medium()))
                .padding([8, 0])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, theme| style(theme)),
                    disabled: Box::new(style),
                    hovered: Box::new(move |_, theme| style(theme)),
                    pressed: Box::new(move |_, theme| style(theme)),
                })
                .on_press(AppMessage::Workspaces(message)),
        )
        .push(
            container(widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .class(theme::Container::custom(move |theme| container::Style {
                    background: Some(Background::Color(if active {
                        color(theme)
                    } else {
                        Color::TRANSPARENT
                    })),
                    ..Default::default()
                })),
        )
        .width(Length::Shrink)
        .into()
}

fn file_row<'a>(
    icon: &'static [u8],
    name: &'a str,
    detail: &'a str,
    remove: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    Row::new()
        .push(lucide(icon, 16))
        .push(
            Column::new()
                .push(text(name).size(14.0))
                .push(muted(detail, 12.0))
                .width(Length::Fill),
        )
        .push(icon_button(icons::X, 14, 28.0, Btn::Ghost, remove))
        .spacing(12)
        .padding([8, 0])
        .align_y(Alignment::Center)
        .into()
}

fn memory_row<'a>(
    content: widget::Text<'a, cosmic::Theme>,
    date: &'a str,
    remove: Option<AppMessage>,
) -> Element<'a, AppMessage> {
    Row::new()
        .push(content.size(14.0).width(Length::Fill))
        .push(muted(date, 12.0))
        .push(icon_button(icons::X, 14, 28.0, Btn::Ghost, remove))
        .spacing(12)
        .padding([8, 0])
        .align_y(Alignment::Center)
        .into()
}
