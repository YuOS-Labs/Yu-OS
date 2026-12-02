//! Human Workspace reducer and Fluent widgets over one canonical service.

use crate::{Message as AppMessage, fl};
use yuos_agent_protocol::workspaces::*;
use cosmic::{
    Element,
    iced::{Alignment, Length, widget::text_editor},
    theme,
    widget::{self, Column, Row, container, scrollable, text},
};
use crate::pages::{dropdown, md_button, text_field};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted};

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/workspaces.rs"
    ));
}

fn input<'a>(placeholder: &str, value: &'a str, map: fn(String) -> Message, enabled: bool) -> Element<'a, AppMessage> {
    let field = text_field(placeholder, value).width(Length::Fill);
    if enabled { field.on_input(move |value| AppMessage::Workspaces(map(value))).into() } else { field.into() }
}

fn textarea<'a>(content: &'a text_editor::Content, map: fn(text_editor::Action) -> Message, enabled: bool) -> Element<'a, AppMessage> {
    let editor = widget::text_editor(content)
        .min_height(64.0)
        .padding([8, 12])
        .size(14.0)
        .class(cosmic::theme::iced::TextEditor::Custom(Box::new(styles::editor)));
    if enabled { editor.on_action(move |action| AppMessage::Workspaces(map(action))).into() } else { editor.into() }
}

fn labelled<'a>(label: &'a str, field: Element<'a, AppMessage>) -> Element<'a, AppMessage> {
    Column::new().spacing(4).push(text(label).size(14.0)).push(field).into()
}

fn card<'a>(heading: String, body: Column<'a, AppMessage, cosmic::Theme>) -> Element<'a, AppMessage> {
    container(Column::new().spacing(12).push(text(heading).size(16.0).font(medium()).line_height(cosmic::iced::widget::text::LineHeight::Absolute(24.0.into()))).push(body.spacing(12)))
        .padding(16)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::card))
        .into()
}

fn divided<'a>(body: Column<'a, AppMessage, cosmic::Theme>) -> Element<'a, AppMessage> {
    Column::new().spacing(8).push(crate::pages::hrule()).push(body.spacing(4)).into()
}

#[derive(Debug, Clone)]
pub enum Message {
    Show,
    Close,
    Refresh,
    Select(String),
    Create,
    Save,
    ReviewRevision,
    Name(String),
    Description(text_editor::Action),
    Context(text_editor::Action),
    OpenSelect(Option<&'static str>),
    OriginId(String),
    ToggleNote(String, bool),
    SourceTag(String),
    SelectedPath(String),
    AddSelected,
    RemoveSelected(usize),
    TargetKind(bool),
    TargetId(String),
    Expiry(String),
    DeleteConfirmed(bool),
    ReadTag(String),
    CreateName(String),
    TagPath(String),
    PickTag(bool),
    Tag,
    RemoveTag(String),
    NoteTitle(String),
    NoteContent(text_editor::Action),
    AddNote,
    ForgetNote(String),
    Activity(String),
    AttachActivity,
    DetachActivity(String),
    Query(String),
    Search,
    SourcePath(String),
    ReadSource,
    ReadHit(String, String),
    NextSource,
    Index,
    RegisterIndex(String),
    BeginDelete,
    ConfirmDelete,
    CancelDelete,
    Archive(bool),

    AllowLink,
    RevokeLink(String),
    PreviewNote(String, String),
    PreviewSource(String, String),
    InspectOrigin(String),
    FileChosen(u64, Result<Option<String>, String>),
    Fetched(u64, Result<Box<Response>, String>),
}
#[derive(Debug, Clone)]
pub(crate) enum Action {
    List,
    Get(String),
    Origin(String),
    Control(WorkspaceAction),
    Read(String, WorkspaceRead),
    Preview(String, WorkspaceRead, ReadTarget),
    Index(IndexRequest),
}
pub(crate) struct Request {
    pub generation: u64,
    pub action: Action,
}
#[derive(Debug, Clone)]
pub enum Response {
    List(WorkspaceList),
    View(WorkspaceView),
    Origin(WorkspaceView),
    Read(crate::bridge::workspaces::ReadResult),
    Index(IndexSourceResult),
}
pub(crate) struct Workspaces {
    visible: bool,
    generation: u64,
    busy: bool,
    mutation: bool,
    error: Option<String>,
    notice: Option<String>,
    records: Vec<Workspace>,
    selected: Option<String>,
    view: Option<WorkspaceView>,
    origin: Option<WorkspaceView>,
    draft: WorkspaceDraft,
    draft_revision: Option<u64>,
    dirty: bool,
    create_name: String,
    tag_path: String,
    note_title: String,
    note_content: String,
    activity: String,
    query: String,
    source_path: String,
    source: Option<SourcePage>,
    source_preview: Option<(String, ReadTarget)>,
    note_preview: Option<NotePreview>,
    search: Option<SearchResult>,
    index: Option<IndexStatus>,
    delete: Option<Workspace>,
    pending_save: bool,
    open_select: Option<&'static str>,
    description: text_editor::Content,
    context: text_editor::Content,
    note_editor: text_editor::Content,
    origin_id: Option<String>,
    note_ids: Vec<String>,
    source_tag: Option<String>,
    selected_path: String,
    selected_sources: Vec<SelectedSource>,
    target_job: bool,
    target_id: String,
    expiry: String,
    delete_confirmed: bool,
}
impl Default for Workspaces {
    fn default() -> Self {
        Self{visible:false,generation:0,busy:false,mutation:false,error:None,notice:None,
        records:Vec::new(),selected:None,view:None,origin:None,draft:WorkspaceDraft{name:String::new(),description:String::new(),context:String::new()},
        draft_revision:None,dirty:false,create_name:String::new(),tag_path:String::new(),note_title:String::new(),note_content:String::new(),
        activity:String::new(),query:String::new(),source_path:String::new(),source:None,source_preview:None,note_preview:None,search:None,index:None,delete:None,
        pending_save:false,open_select:None,description:text_editor::Content::new(),context:text_editor::Content::new(),note_editor:text_editor::Content::new(),
        origin_id:None,note_ids:Vec::new(),source_tag:None,selected_path:String::new(),selected_sources:Vec::new(),target_job:false,target_id:String::new(),
        expiry:"60".into(),delete_confirmed:false}
    }
}
impl Workspaces {
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }
    pub(crate) fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }
    pub(crate) fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.records
            .iter()
            .find(|workspace| workspace.id == id)
            .map_or(id, |workspace| workspace.name.as_str())
    }
    pub(crate) fn active_records(&self) -> impl Iterator<Item = (&str, &str)> {
        self.records
            .iter()
            .filter(|workspace| workspace.state == WorkspaceState::Active)
            .map(|workspace| (workspace.id.as_str(), workspace.name.as_str()))
    }
    pub(crate) fn select_for_chat(&mut self, id: Option<String>) {
        self.selected = id;
        if self.selected.is_none() {
            self.view = None;
        }
    }
    pub(crate) fn hide(&mut self) {
        self.visible = false;
        if !self.mutation {
            self.generation = self.generation.wrapping_add(1);
            self.busy = false;
        }
    }
    fn adopt(&mut self, view: WorkspaceView) {
        if !self.dirty {
            self.draft = WorkspaceDraft {
                name: view.workspace.name.clone(),
                description: view.workspace.description.clone(),
                context: view.workspace.context.clone(),
            };
            self.draft_revision = Some(view.workspace.revision);
            self.description = text_editor::Content::with_text(&view.workspace.description);
            self.context = text_editor::Content::with_text(&view.workspace.context);
        }
        self.selected = Some(view.workspace.id.clone());
        self.records.retain(|record| record.id != view.workspace.id);
        if view.workspace.state != WorkspaceState::Deleted {
            self.records.push(view.workspace.clone());
        }
        self.view = Some(view);
        self.source = None;
        self.source_preview = None;
        self.note_preview = None;
        self.search = None;
        self.index = None;
        self.origin = None;
        self.delete = None;
    }
    pub(crate) fn update(&mut self, message: Message, connected: bool) -> Option<Request> {
        if let Message::Fetched(generation, result) = message {
            if generation != self.generation {
                return None;
            }
            self.busy = false;
            self.mutation = false;
            match result {
                Ok(response) => {
                    self.error = None;
                    match *response {
                        Response::List(list) => self.records = list.workspaces,
                        Response::View(view) => {
                            if self.pending_save {
                                self.dirty = false;
                            }
                            self.notice = Some(if view.workspace.cleanup_pending {
                                fl!("spaces-cleanup-pending")
                            } else {
                                fl!("spaces-acknowledged")
                            });
                            self.adopt(view);
                        }
                        Response::Origin(view) => self.origin = Some(view),
                        Response::Read(crate::bridge::workspaces::ReadResult::Source(page)) => {
                            self.source = Some(page)
                        }
                        Response::Read(crate::bridge::workspaces::ReadResult::Note(note)) => {
                            self.note_preview = Some(note)
                        }
                        Response::Read(crate::bridge::workspaces::ReadResult::Search(result)) => {
                            self.source = None;
                            self.source_preview = None;
                            self.search = Some(result);
                        }
                        Response::Read(crate::bridge::workspaces::ReadResult::Index(status)) => {
                            self.index = Some(status)
                        }
                        Response::Index(result) => {
                            self.notice = Some(format!("{}\n{}", result.coverage, result.indexing))
                        }
                    }
                }
                Err(error) => self.error = Some(format!("{error}\n{}", fl!("spaces-no-replay"))),
            }
            self.pending_save = false;
            return None;
        }
        if let Message::FileChosen(generation, result) = message {
            if generation == self.generation {
                self.busy = false;
                match result {
                    Ok(Some(path)) => self.tag_path = path,
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            return None;
        }
        if matches!(message, Message::Close) {
            self.hide();
            return None;
        }
        if let Message::OpenSelect(key) = message {
            self.open_select = key;
            return None;
        }
        self.open_select = None;
        if self.busy {
            return None;
        }
        let action = match message {
            Message::Show => {
                self.visible = true;
                Action::List
            }
            Message::Refresh => {
                self.error = None;
                match &self.selected {
                    Some(id) => Action::Get(id.clone()),
                    None => Action::List,
                }
            }
            Message::Select(id) if id.is_empty() => {
                self.selected = None;
                self.view = None;
                self.dirty = false;
                self.error = None;
                Action::List
            }
            Message::Select(id) => {
                self.selected = Some(id.clone());
                self.view = None;
                self.dirty = false;
                self.error = None;
                Action::Get(id)
            }
            Message::CreateName(value) => {
                self.create_name = value;
                return None;
            }
            Message::Name(value) => {
                self.draft.name = value;
                self.dirty = true;
                return None;
            }
            Message::Description(action) => {
                if action.is_edit() {
                    self.dirty = true;
                }
                self.description.perform(action);
                self.draft.description = self.description.text();
                return None;
            }
            Message::Context(action) => {
                if action.is_edit() {
                    self.dirty = true;
                }
                self.context.perform(action);
                self.draft.context = self.context.text();
                return None;
            }
            Message::OriginId(id) => {
                self.origin_id = (!id.is_empty()).then_some(id);
                self.origin = None;
                self.note_ids.clear();
                self.selected_sources.clear();
                return None;
            }
            Message::ToggleNote(id, checked) => {
                self.note_ids.retain(|note| *note != id);
                if checked {
                    self.note_ids.push(id);
                }
                return None;
            }
            Message::SourceTag(id) => {
                self.source_tag = (!id.is_empty()).then_some(id);
                return None;
            }
            Message::SelectedPath(value) => {
                self.selected_path = value;
                return None;
            }
            Message::AddSelected => {
                if let Some(tag_id) = self.source_tag.clone() {
                    self.selected_sources.push(SelectedSource { tag_id, path: std::mem::take(&mut self.selected_path) });
                }
                return None;
            }
            Message::RemoveSelected(index) => {
                if index < self.selected_sources.len() {
                    self.selected_sources.remove(index);
                }
                return None;
            }
            Message::TargetKind(job) => {
                self.target_job = job;
                return None;
            }
            Message::TargetId(value) => {
                self.target_id = value;
                return None;
            }
            Message::Expiry(value) => {
                self.expiry = value;
                return None;
            }
            Message::DeleteConfirmed(value) => {
                self.delete_confirmed = value;
                return None;
            }
            Message::ReviewRevision => {
                self.draft_revision = self.view.as_ref().map(|view| view.workspace.revision);
                return None;
            }
            Message::TagPath(value) => {
                self.tag_path = value;
                return None;
            }
            Message::NoteTitle(value) => {
                self.note_title = value;
                return None;
            }
            Message::NoteContent(action) => {
                self.note_editor.perform(action);
                self.note_content = self.note_editor.text();
                return None;
            }
            Message::Activity(value) => {
                self.activity = value;
                return None;
            }
            Message::Query(value) => {
                self.query = value;
                return None;
            }
            Message::SourcePath(value) => {
                self.source_path = value;
                return None;
            }

            Message::InspectOrigin(id) => Action::Origin(id),
            Message::FileChosen(generation, result) => {
                if generation == self.generation {
                    match result {
                        Ok(Some(path)) => self.tag_path = path,
                        Ok(None) => {}
                        Err(error) => self.error = Some(error),
                    }
                }
                return None;
            }
            Message::Create => Action::Control(WorkspaceAction::Create {
                draft: WorkspaceDraft {
                    name: self.create_name.clone(),
                    description: String::new(),
                    context: String::new(),
                },
            }),
            message => {
                let view = self.view.as_ref()?;
                let id = view.workspace.id.clone();
                let expected_revision = view.workspace.revision;
                match message {
                    Message::Save => {
                        let revision = self.draft_revision?;
                        if revision != expected_revision {
                            self.error = Some(fl!("spaces-stale-draft"));
                            return None;
                        }
                        Action::Control(WorkspaceAction::Update {
                            id,
                            expected_revision: revision,
                            draft: self.draft.clone(),
                        })
                    }
                    Message::Tag => Action::Control(WorkspaceAction::Tag {
                        id,
                        expected_revision,
                        path: self.tag_path.clone(),
                        kind: None,
                    }),
                    Message::RemoveTag(tag_id) => Action::Control(WorkspaceAction::Untag {
                        id,
                        expected_revision,
                        tag_id,
                    }),
                    Message::AddNote => Action::Control(WorkspaceAction::PutNote {
                        id,
                        expected_revision,
                        note_id: None,
                        note: NoteDraft {
                            title: self.note_title.clone(),
                            content: self.note_content.clone(),
                        },
                    }),
                    Message::ForgetNote(note_id) => Action::Control(WorkspaceAction::ForgetNote {
                        id,
                        expected_revision,
                        note_id,
                    }),
                    Message::AttachActivity => Action::Control(WorkspaceAction::BindActivity {
                        id,
                        expected_revision,
                        activity_id: self.activity.clone(),
                    }),
                    Message::DetachActivity(activity_id) => {
                        Action::Control(WorkspaceAction::UnbindActivity {
                            id,
                            expected_revision,
                            activity_id,
                        })
                    }
                    Message::Archive(archived) => Action::Control(WorkspaceAction::Archive {
                        id,
                        expected_revision,
                        archived,
                    }),
                    Message::BeginDelete => {
                        self.delete_confirmed = false;
                        self.delete = Some(view.workspace.clone());
                        return None;
                    }
                    Message::CancelDelete => {
                        self.delete = None;
                        return None;
                    }
                    Message::ConfirmDelete => {
                        let selected = self.delete.as_ref()?;
                        Action::Control(WorkspaceAction::Delete {
                            id: selected.id.clone(),
                            expected_revision: selected.revision,
                            confirm: true,
                        })
                    }
                    Message::Search => Action::Read(
                        id,
                        WorkspaceRead::Search {
                            query: self.query.clone(),
                            limit: 10,
                        },
                    ),
                    Message::ReadSource => Action::Read(
                        id,
                        WorkspaceRead::Source {
                            path: self.source_path.clone(),
                            link_id: None,
                            offset: 0,
                            max_chars: 4096,
                            revision: None,
                        },
                    ),
                    Message::ReadTag(path) => Action::Read(
                        id,
                        WorkspaceRead::Source {
                            path,
                            link_id: None,
                            offset: 0,
                            max_chars: 4096,
                            revision: None,
                        },
                    ),
                    Message::ReadHit(path, revision) => Action::Read(
                        id,
                        WorkspaceRead::Source {
                            path,
                            link_id: None,
                            offset: 0,
                            max_chars: 4096,
                            revision: Some(revision),
                        },
                    ),
                    Message::NextSource => {
                        let page = self.source.as_ref()?;
                        let request = WorkspaceRead::Source {
                            path: page.path.clone(),
                            link_id: self.source_preview.as_ref().map(|(id, _)| id.clone()),
                            offset: page.next_offset?,
                            max_chars: 4096,
                            revision: Some(page.revision.clone()),
                        };
                        match &self.source_preview {
                            Some((_, target)) => Action::Preview(id, request, target.clone()),
                            None => Action::Read(id, request),
                        }
                    }
                    Message::Index => Action::Read(id, WorkspaceRead::Index),
                    Message::RegisterIndex(tag_id) => Action::Index(IndexRequest {
                        id,
                        expected_revision,
                        tag_id,
                    }),
                    Message::RevokeLink(link_id) => Action::Control(WorkspaceAction::RevokeLink {
                        id,
                        expected_revision,
                        link_id,
                    }),
                    Message::PreviewNote(link_id, note_id) => {
                        let link = self
                            .view
                            .as_ref()?
                            .workspace
                            .read_links
                            .iter()
                            .find(|link| link.id == link_id && link.note_ids.contains(&note_id))?;
                        Action::Preview(
                            id,
                            WorkspaceRead::Note {
                                note_id,
                                link_id: Some(link_id),
                            },
                            link.target.clone(),
                        )
                    }
                    Message::PreviewSource(link_id, path) => {
                        let link =
                            self.view
                                .as_ref()?
                                .workspace
                                .read_links
                                .iter()
                                .find(|link| {
                                    link.id == link_id
                                        && link.sources.iter().any(|source| source.path == path)
                                })?;
                        Action::Preview(
                            id,
                            WorkspaceRead::Source {
                                path,
                                link_id: Some(link_id),
                                offset: 0,
                                max_chars: 4096,
                                revision: None,
                            },
                            link.target.clone(),
                        )
                    }
                    Message::AllowLink => {
                        let minutes: i64 = self.expiry.parse().ok()?;
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
                        let (y, m, d, secs) = crate::pages::civil(now + minutes * 60_000);
                        let target_id = self.target_id.clone();
                        Action::Control(WorkspaceAction::ReadLink {
                            id,
                            expected_revision,
                            source_workspace_id: self.origin.as_ref()?.workspace.id.clone(),
                            target: if self.target_job { ReadTarget::Job { id: target_id } } else { ReadTarget::Conversation { id: target_id } },
                            note_ids: self.note_ids.clone(),
                            sources: self.selected_sources.clone(),
                            expires_at: format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60),
                        })
                    }                    _ => return None,
                }
            }
        };
        if !connected {
            self.error = Some(fl!("bridge-offline"));
            return None;
        }
        if let Action::Control(action) = &action {
            if let Err(error) = action.validate() {
                self.error = Some(error);
                return None;
            }
            self.pending_save = matches!(action, WorkspaceAction::Update { .. });
        }
        match &action {
            Action::Read(_, WorkspaceRead::Source { .. }) => {
                self.source = None;
                self.source_preview = None;
            }
            Action::Preview(
                _,
                WorkspaceRead::Source {
                    link_id: Some(link_id),
                    ..
                },
                target,
            ) => {
                self.source = None;
                self.source_preview = Some((link_id.clone(), target.clone()));
            }
            _ => {}
        }
        self.busy = true;
        self.mutation = matches!(action, Action::Control(_) | Action::Index(_));
        self.error = None;
        self.notice = None;
        self.generation = self.generation.wrapping_add(1);
        Some(Request {
            generation: self.generation,
            action,
        })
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
    pub(crate) fn view(&self) -> Element<'_, AppMessage> {
        let on = |message: Message, enabled: bool| enabled.then_some(AppMessage::Workspaces(message));
        let md = |label: &'static str, kind: Btn, message: Message, enabled: bool| -> Element<'_, AppMessage> {
            md_button(None, label, kind, on(message, enabled)).into()
        };
        let sm = |label: String, message: Message, enabled: bool| -> Element<'_, AppMessage> {
            owned(label, true, Btn::Outline, on(message, enabled))
        };
        let open = |key: &'static str| self.open_select == Some(key);
        let toggle = |key: &'static str, enabled: bool| on(Message::OpenSelect(if open(key) { None } else { Some(key) }), enabled);
        let close = AppMessage::Workspaces(Message::OpenSelect(None));
        let sm_text = |value: String| -> Element<'_, AppMessage> { text(value).size(14.0).into() };
        let xs_text = |value: String| -> Element<'_, AppMessage> { text(value).size(12.0).into() };
        let code = |value: String, size: f32| -> Element<'_, AppMessage> { text(value).size(size).font(cosmic::iced::Font::MONOSPACE).into() };

        let mut content = Column::new()
            .spacing(16)
            .max_width(1024)
            .push(
                Row::new()
                    .align_y(Alignment::Center)
                    .push(text("Workspaces").size(20.0).font(crate::views::semibold()))
                    .push(widget::space::horizontal())
                    .push(md("Refresh Workspaces", Btn::Outline, Message::Refresh, !self.busy)),
            )
            .push(muted("Long-lived shared context above Activities, not a coding worktree or cwd. Conversations remain independent. Tags share only reads; they grant no write, execution, delivery or App permissions.", 14.0));
        if let Some(error) = &self.error {
            content = content.push(colored(error, 16.0, styles::active().destructive));
        }
        if let Some(notice) = &self.notice {
            content = content.push(sm_text(notice.clone()));
        }
        let current = self.selected.as_ref().and_then(|id| self.records.iter().find(|record| &record.id == id));
        let mut options = vec![("No Workspace selected".to_string(), AppMessage::Workspaces(Message::Select(String::new())))];
        options.extend(self.records.iter().map(|record| {
            (format!("{} · {}", record.name, state_label(record.state)), AppMessage::Workspaces(Message::Select(record.id.clone())))
        }));
        content = content.push(card(
            "Select or create".into(),
            Column::new()
                .push(dropdown(
                    current.map(|record| format!("{} · {}", record.name, state_label(record.state))),
                    "No Workspace selected",
                    options,
                    open("workspace"),
                    toggle("workspace", !self.busy),
                    close.clone(),
                    960.0,
                    true,
                ))
                .push(
                    Row::new()
                        .spacing(8)
                        .push(input("", &self.create_name, Message::CreateName, !self.busy))
                        .push(md("Create Workspace", Btn::Primary, Message::Create, !self.busy && !self.create_name.trim().is_empty())),
                ),
        ));
        if let Some(view) = &self.view {
            let workspace = &view.workspace;
            let closed = workspace.state != WorkspaceState::Active;
            let deleted = workspace.state == WorkspaceState::Deleted;
            let disabled = self.busy || self.error.is_some();

            let mut actions = Row::new().spacing(8).push(owned(
                "New conversation in this Workspace".into(),
                false,
                Btn::Primary,
                (!disabled && !closed).then_some(AppMessage::NewWorkspaceConversation(Some(workspace.id.clone()))),
            ));
            if !deleted {
                actions = actions.push(md(if closed { "Restore" } else { "Archive" }, Btn::Outline, Message::Archive(!closed), !disabled));
            }
            actions = actions.push(md(
                if workspace.cleanup_pending { "Retry checked cleanup" } else { "Delete Workspace" },
                Btn::Destructive,
                Message::BeginDelete,
                !self.busy && (!deleted || workspace.cleanup_pending),
            ));
            let mut detail = Column::new().push(code(workspace.id.clone(), 12.0)).push(actions);
            if workspace.cleanup_pending {
                detail = detail.push(sm_text("Sharing is deleted; worker retirement is still pending. This is not terminal cleanup proof.".into()));
            }
            let editable = !disabled && !deleted;
            detail = detail
                .push(labelled("Name", input("", &self.draft.name, Message::Name, editable)))
                .push(labelled("Description", textarea(&self.description, Message::Description, editable)))
                .push(labelled("Shared background", textarea(&self.context, Message::Context, editable)))
                .push(xs_text(format!(
                    "Draft revision {}. Background is labelled data, not system policy.",
                    self.draft_revision.map(|revision| revision.to_string()).unwrap_or_default()
                )));
            if self.draft_revision != Some(workspace.revision) {
                detail = detail.push(md(
                    "I reviewed the displayed revision; apply this retained draft to it",
                    Btn::Outline,
                    Message::ReviewRevision,
                    !disabled,
                ));
            }
            detail = detail.push(md(
                "Save shared context",
                Btn::Primary,
                Message::Save,
                editable && !self.draft.name.trim().is_empty() && self.draft_revision == Some(workspace.revision),
            ));
            content = content.push(card(
                format!("{} · {} · revision {}", workspace.name, state_label(workspace.state), workspace.revision),
                detail,
            ));

            let mut notes = Column::new();
            for note in &view.notes {
                let origin = match &note.source {
                    NoteSource::OwnerNote => "Owner note".to_string(),
                    NoteSource::AgentReport => format!("Agent report · Job {}", note.source_job_id.as_deref().unwrap_or("")),
                };
                notes = notes.push(divided(
                    Column::new()
                        .push(text(format!("{} · {}", note.title, origin)).size(14.0).font(medium()))
                        .push(code(note.content.clone(), 14.0))
                        .push(xs_text(format!(
                            "Note {} · revision {}. A note/report is a remembered claim, not current fact or authority.",
                            note.id, note.revision
                        )))
                        .push(sm("Remove shared note".into(), Message::ForgetNote(note.id.clone()), editable)),
                ));
            }
            notes = notes
                .push(input("Note title", &self.note_title, Message::NoteTitle, editable))
                .push(textarea(&self.note_editor, Message::NoteContent, editable))
                .push(md(
                    "Add owner note / correction",
                    Btn::Primary,
                    Message::AddNote,
                    editable && !self.note_title.trim().is_empty() && !self.note_content.trim().is_empty(),
                ));
            content = content.push(card("Sourced shared notes".into(), notes));

            let live = !disabled && !closed;
            let mut sources = Column::new()
                .push(xs_text("A folder tag includes present and future descendants. Indexing is independent: registering a directory indexes its supported personal files globally, but does not share those files with other Workspaces.".into()))
                .push(
                    Row::new()
                        .spacing(8)
                        .push(input("/absolute/personal/file-or-folder", &self.tag_path, Message::TagPath, live))
                        .push(md("Tag file / folder", Btn::Primary, Message::Tag, live && self.tag_path.starts_with('/'))),
                );
            for tag in &view.tags {
                let mut buttons = Row::new()
                    .spacing(8)
                    .push(sm("Register this source directory for indexing".into(), Message::RegisterIndex(tag.id.clone()), live))
                    .push(sm("Remove tag".into(), Message::RemoveTag(tag.id.clone()), editable));
                if matches!(tag.kind, ResourceKind::File) {
                    buttons = buttons.push(sm("Read this file".into(), Message::ReadTag(tag.path.clone()), live));
                }
                sources = sources.push(divided(
                    Column::new()
                        .push(code(tag.path.clone(), 14.0))
                        .push(sm_text(format!("{} · tag {}", kind_label(&tag.kind), tag.id)))
                        .push(buttons),
                ));
            }
            sources = sources.push(md("Check local index readiness", Btn::Outline, Message::Index, live));
            if let Some(index) = &self.index {
                sources = sources.push(
                    Column::new()
                        .push(sm_text(format!(
                            "Local model {}: {} · {}",
                            index.embedding.model,
                            if index.embedding.configured { "configured" } else { "not ready" },
                            index.embedding.detail.as_deref().unwrap_or("")
                        )))
                        .push(sm_text(format!(
                            "{} indexed sources · {} chunks · {}",
                            index.corpus.indexed_sources, index.corpus.indexed_chunks, index.corpus.state
                        )))
                        .push(sm_text(index.corpus.freshness.clone().unwrap_or_default()))
                        .push(sm_text(index.store.clone()))
                        .push(sm_text(index.formats.clone())),
                );
            }
            sources = sources.push(
                Row::new()
                    .spacing(8)
                    .push(input("", &self.query, Message::Query, live))
                    .push(md("Search shared sources", Btn::Primary, Message::Search, live && !self.query.trim().is_empty())),
            );
            if let Some(result) = &self.search {
                sources = sources.push(xs_text(format!(
                    "{}. Scores are relevance, not confidence. {}",
                    result.coverage, result.source_errors
                )));
                for hit in &result.hits {
                    sources = sources.push(divided(
                        Column::new()
                            .push(code(hit.path.clone(), 14.0))
                            .push(code(hit.snippet.clone(), 14.0))
                            .push(sm_text(format!(
                                "{} · indexed {} · {:.3}",
                                hit.source,
                                crate::pages::locale(hit.indexed_at_ms as i64),
                                hit.score
                            )))
                            .push(sm("Read rechecked source".into(), Message::ReadHit(hit.path.clone(), hit.revision.clone()), !disabled)),
                    ));
                }
            }
            sources = sources.push(
                Row::new()
                    .spacing(8)
                    .push(input("Exact file inside a tagged folder", &self.source_path, Message::SourcePath, live))
                    .push(md("Read source", Btn::Primary, Message::ReadSource, live && self.source_path.starts_with('/'))),
            );
            if let Some(page) = &self.source {
                let mut column = Column::new()
                    .spacing(8)
                    .push(code(format!("{} · revision {}", page.path, page.revision), 14.0))
                    .push(sm_text(format!("{} · {}/{} characters", page.source, page.offset, page.total_chars)))
                    .push(code(page.content.clone(), 14.0));
                if page.next_offset.is_some() {
                    column = column.push(md("Next revision-bound page", Btn::Outline, Message::NextSource, live));
                }
                sources = sources.push(column);
            }
            content = content.push(card("Read-only files and folders".into(), sources));

            let mut activities = Column::new();
            for id in &view.activity_ids {
                activities = activities.push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            widget::button::custom(text(id.clone()).size(14.0))
                                .padding(0)
                                .class(styles::btn(Btn::Subtle))
                                .on_press(AppMessage::Activities(crate::activities::Message::Open(id.clone()))),
                        )
                        .push(sm("Detach paused Activity".into(), Message::DetachActivity(id.clone()), !disabled)),
                );
            }
            activities = activities
                .push(
                    Row::new()
                        .spacing(8)
                        .push(input("", &self.activity, Message::Activity, live))
                        .push(md("Attach idle Activity", Btn::Primary, Message::AttachActivity, live && !self.activity.is_empty())),
                )
                .push(xs_text("Stop exact Activity Jobs before moving it. Existing conversations with history stay in their original context domain.".into()));
            content = content.push(card("Activities".into(), activities));

            let others: Vec<_> = self
                .records
                .iter()
                .filter(|record| record.id != workspace.id && record.state == WorkspaceState::Active)
                .collect();
            let origin_name = self.origin_id.as_ref().and_then(|id| others.iter().find(|record| &record.id == id)).map(|record| record.name.clone());
            let mut origin_options = vec![("Select another active Workspace".to_string(), AppMessage::Workspaces(Message::OriginId(String::new())))];
            origin_options.extend(others.iter().map(|record| (record.name.clone(), AppMessage::Workspaces(Message::OriginId(record.id.clone())))));
            let mut reads = Column::new()
                .push(xs_text("Select exact notes/files, an existing Job or canonical conversation, and expiry (at most 24 hours). No recursive grant, transcript sharing, automatic import or App authority is created. Revocation prevents future reads; already-sent bytes cannot be unseen.".into()))
                .push(
                    Row::new()
                        .spacing(8)
                        .push(dropdown(origin_name, "Select another active Workspace", origin_options, open("origin"), toggle("origin", live), close.clone(), 260.0, false))
                        .push(match &self.origin_id {
                            Some(id) => md("Inspect source selection", Btn::Outline, Message::InspectOrigin(id.clone()), live),
                            None => md("Inspect source selection", Btn::Outline, Message::Refresh, false),
                        }),
                );
            if let Some(origin) = &self.origin {
                for note in &origin.notes {
                    let id = note.id.clone();
                    let mut check = widget::checkbox(self.note_ids.contains(&note.id))
                        .label(format!("{} · {} · {}", note.title, note_source_label(&note.source), note.id))
                        .size(13.0)
                        .text_size(14.0);
                    if !disabled {
                        check = check.on_toggle(move |checked| AppMessage::Workspaces(Message::ToggleNote(id.clone(), checked)));
                    }
                    reads = reads.push(check);
                }
                let tag_label = self
                    .source_tag
                    .as_ref()
                    .and_then(|id| origin.tags.iter().find(|tag| &tag.id == id))
                    .map(|tag| format!("{} · {}", tag.path, kind_label(&tag.kind)));
                let mut tag_options = vec![("Select a live source tag".to_string(), AppMessage::Workspaces(Message::SourceTag(String::new())))];
                tag_options.extend(origin.tags.iter().map(|tag| {
                    (format!("{} · {}", tag.path, kind_label(&tag.kind)), AppMessage::Workspaces(Message::SourceTag(tag.id.clone())))
                }));
                reads = reads
                    .push(dropdown(tag_label, "Select a live source tag", tag_options, open("tag"), toggle("tag", !disabled), close.clone(), 960.0, true))
                    .push(input("Exact file path (directories are not recursive temporary grants)", &self.selected_path, Message::SelectedPath, !disabled))
                    .push(md(
                        "Select this exact file",
                        Btn::Outline,
                        Message::AddSelected,
                        !disabled
                            && self.source_tag.is_some()
                            && self.selected_path.starts_with('/')
                            && self.note_ids.len() + self.selected_sources.len() < 16,
                    ));
            }
            for (index, source) in self.selected_sources.iter().enumerate() {
                reads = reads.push(
                    Row::new()
                        .spacing(8)
                        .push(code(source.path.clone(), 14.0))
                        .push(
                            widget::button::custom(text("Remove selection").size(14.0))
                                .padding(0)
                                .class(styles::btn(Btn::Subtle))
                                .on_press_maybe(on(Message::RemoveSelected(index), !self.busy)),
                        ),
                );
            }
            let expiry = self.expiry.parse::<i64>().ok().filter(|minutes| (1..=1440).contains(minutes));
            reads = reads
                .push(dropdown(
                    Some(if self.target_job { "Exact current Job" } else { "Exact canonical conversation" }.to_string()),
                    "",
                    vec![
                        ("Exact canonical conversation".to_string(), AppMessage::Workspaces(Message::TargetKind(false))),
                        ("Exact current Job".to_string(), AppMessage::Workspaces(Message::TargetKind(true))),
                    ],
                    open("target"),
                    toggle("target", live),
                    close,
                    960.0,
                    true,
                ))
                .push(input(if self.target_job { "Job UUID" } else { "ses_..." }, &self.target_id, Message::TargetId, live))
                .push(labelled("Expiry in minutes (1-1440)", input("", &self.expiry, Message::Expiry, live)))
                .push(md(
                    "Allow only these selected temporary reads",
                    Btn::Primary,
                    Message::AllowLink,
                    live && self.origin.is_some()
                        && !self.target_id.is_empty()
                        && (!self.note_ids.is_empty() || !self.selected_sources.is_empty())
                        && expiry.is_some(),
                ));
            for link in &workspace.read_links {
                let mut column = Column::new()
                    .push(sm_text(format!(
                        "{} · from {} · {} · expires {}",
                        link.id,
                        link.source_workspace_id,
                        target_label(&link.target),
                        link.expires_at
                    )))
                    .push(sm_text(format!(
                        "{} notes · {} exact files. Preview uses this exact saved binding, not global access.",
                        link.note_ids.len(),
                        link.sources.len()
                    )));
                for note_id in &link.note_ids {
                    column = column.push(sm(
                        format!("Preview selected note {note_id}"),
                        Message::PreviewNote(link.id.clone(), note_id.clone()),
                        live,
                    ));
                }
                for source in &link.sources {
                    column = column.push(sm(
                        format!("Preview selected file {}", source.path),
                        Message::PreviewSource(link.id.clone(), source.path.clone()),
                        live,
                    ));
                }
                column = column.push(sm("Revoke temporary read".into(), Message::RevokeLink(link.id.clone()), live));
                reads = reads.push(divided(column));
            }
            if let Some(preview) = &self.note_preview {
                reads = reads.push(
                    Column::new()
                        .spacing(4)
                        .push(sm_text(format!(
                            "Imported {} · source Workspace {}",
                            match preview.note.source {
                                NoteSource::OwnerNote => "owner note",
                                NoteSource::AgentReport => "Agent report",
                            },
                            preview.source_workspace_id
                        )))
                        .push(sm_text(format!("{} · revision {}", preview.note.title, preview.note.revision)))
                        .push(code(preview.note.content.clone(), 14.0))
                        .push(sm_text(preview.evidence.clone())),
                );
            }
            content = content.push(card("Explicit temporary cross-Workspace reads".into(), reads));
        }
        if let Some(workspace) = &self.delete {
            let check = widget::checkbox(self.delete_confirmed)
                .label("I confirm deletion of this displayed Workspace revision")
                .size(13.0)
                .text_size(14.0);
            let check = if self.busy { check } else { check.on_toggle(|checked| AppMessage::Workspaces(Message::DeleteConfirmed(checked))) };
            content = content.push(
                container(
                    Column::new()
                        .spacing(12)
                        .push(text(format!("Delete {}, revision {}?", workspace.name, workspace.revision)).size(16.0).font(medium()))
                        .push(sm_text("Shared context/tags are removed, automatic work stops, Activities pause, exact Jobs cancel, and pending checked retirement is reported. Source files, conversations, receipts and audit are retained.".into()))
                        .push(check)
                        .push(
                            Row::new()
                                .spacing(8)
                                .push(md("Confirm deletion / checked cleanup", Btn::Destructive, Message::ConfirmDelete, !self.busy && self.delete_confirmed))
                                .push(md("Keep Workspace", Btn::Outline, Message::CancelDelete, !self.busy)),
                        ),
                )
                .padding(16)
                .width(Length::Fill)
                .class(theme::Container::custom(|theme| {
                    let mut style = styles::card(theme);
                    style.border.color = styles::palette(theme).destructive;
                    style
                })),
            );
        }
        scrollable(container(content).padding(16).center_x(Length::Fill)).into()
    }
}

fn owned<'a>(label: String, small: bool, kind: Btn, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    widget::button::custom(container(text(label).size(14.0).font(medium())).center_y(Length::Fill))
        .height(Length::Fixed(if small { 32.0 } else { 36.0 }))
        .padding([0, if small { 12 } else { 16 }])
        .class(styles::btn(kind))
        .on_press_maybe(on)
        .into()
}
fn state_label(state: WorkspaceState) -> &'static str {
    match state {
        WorkspaceState::Active => "active",
        WorkspaceState::Archived => "archived",
        WorkspaceState::Deleted => "deleted",
    }
}

fn note_source_label(source: &NoteSource) -> &'static str {
    match source {
        NoteSource::OwnerNote => "owner_note",
        NoteSource::AgentReport => "agent_report",
    }
}

fn kind_label(kind: &ResourceKind) -> &'static str {
    match kind {
        ResourceKind::File => "file",
        ResourceKind::Directory => "directory",
    }
}

fn target_label(target: &ReadTarget) -> String {
    match target {
        ReadTarget::Job { id } => format!("job {id}"),
        ReadTarget::Conversation { id } => format!("conversation {id}"),
    }
}
