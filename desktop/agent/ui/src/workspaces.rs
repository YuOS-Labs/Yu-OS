//! Human Workspace reducer and Fluent widgets over one canonical service.

use crate::{Message as AppMessage, fl};
use yuos_agent_protocol::workspaces::*;
use cosmic::{
    Element,
    iced::{Alignment, Length, widget::text_editor},
    theme,
    widget::{self, Column, Row, container, scrollable, text},
};
use crate::icons::{self, lucide};
use crate::pages::{dropdown, md_button, text_field};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted, semibold};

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
    RemoveObject(String),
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
    pending_share: Vec<String>,
    offered: bool,
    tagging_offered: bool,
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
        draft_revision:None,dirty:false,create_name:String::new(),tag_path:String::new(),pending_share:Vec::new(),offered:false,tagging_offered:false,note_title:String::new(),note_content:String::new(),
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
    pub(crate) fn select_for_chat(&mut self, id: Option<String>) {
        self.selected = id;
        if self.selected.is_none() {
            self.view = None;
        }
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
                            if self.tagging_offered {
                                if self.pending_share.is_empty() {
                                    self.offered = false;
                                } else {
                                    self.tag_path = self.pending_share.remove(0);
                                }
                            }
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
            self.tagging_offered = false;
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
                    Message::Tag => {
                        self.tagging_offered = self.offered;
                        if self.tag_path.starts_with("app://") {
                            match WorkspaceObjectRef::parse_uri(&self.tag_path) {
                                Ok(object) => Action::Control(WorkspaceAction::AttachObject {
                                    id,
                                    expected_revision,
                                    object,
                                }),
                                Err(error) => {
                                    self.error = Some(error);
                                    return None;
                                }
                            }
                        } else {
                            Action::Control(WorkspaceAction::Tag {
                                id,
                                expected_revision,
                                path: self.tag_path.clone(),
                                kind: None,
                            })
                        }
                    }
                    Message::RemoveTag(tag_id) => Action::Control(WorkspaceAction::Untag {
                        id,
                        expected_revision,
                        tag_id,
                    }),
                    Message::RemoveObject(member_id) => Action::Control(WorkspaceAction::DetachObject {
                        id,
                        expected_revision,
                        member_id,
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
        let toggle = |key: &'static str, enabled: bool| {
            on(
                Message::OpenSelect(if open(key) { None } else { Some(key) }),
                enabled,
            )
        };
        let close = AppMessage::Workspaces(Message::OpenSelect(None));
        let sm_text = |value: String| -> Element<'_, AppMessage> { text(value).size(13.0).into() };
        let code = |value: String, size: f32| -> Element<'_, AppMessage> {
            text(value).size(size).font(cosmic::iced::Font::MONOSPACE).into()
        };
        let p = styles::active();

        let refresh_btn = widget::button::custom(lucide(icons::REFRESH_CW, 14))
            .padding([7, 9])
            .class(styles::btn(Btn::Ghost))
            .on_press_maybe(on(Message::Refresh, !self.busy));

        // Header: Claude Projects style (overview vs back-navigated workspace detail)
        let header: Element<'_, AppMessage> = if let Some(view) = &self.view {
            let workspace = &view.workspace;
            let closed = workspace.state != WorkspaceState::Active;
            let deleted = workspace.state == WorkspaceState::Deleted;
            let disabled = self.busy || self.error.is_some();

            let mut row = Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(
                    widget::button::custom(
                        Row::new()
                            .spacing(6)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::ARROW_LEFT, 14))
                            .push(text("Workspaces").size(13.0).font(medium())),
                    )
                    .padding([5, 9])
                    .class(styles::btn(Btn::Ghost))
                    .on_press_maybe(on(Message::Select(String::new()), !self.busy)),
                )
                .push(text(&workspace.name).size(18.0).font(semibold()).width(Length::Fill))
                .push(refresh_btn)
                .push(md_button(
                    Some(icons::PLUS),
                    "New chat",
                    Btn::Primary,
                    (!disabled && !closed)
                        .then_some(AppMessage::NewWorkspaceConversation(Some(workspace.id.clone()))),
                ));
            if !deleted {
                row = row.push(md(
                    if closed { "Restore" } else { "Archive" },
                    Btn::Outline,
                    Message::Archive(!closed),
                    !disabled,
                ));
            }
            row = row.push(
                widget::button::custom(lucide(icons::TRASH_2, 14))
                    .padding([7, 9])
                    .class(styles::btn(Btn::Ghost))
                    .on_press_maybe(on(
                        Message::BeginDelete,
                        !self.busy && (!deleted || workspace.cleanup_pending),
                    )),
            );
            row.into()
        } else {
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(text("Workspaces").size(20.0).font(semibold()).width(Length::Fill))
                .push(refresh_btn)
                .into()
        };

        let mut content = Column::new()
            .spacing(18)
            .max_width(980)
            .push(header);

        if let Some(error) = &self.error {
            content = content.push(
                container(colored(error, 13.0, p.destructive))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                        background: Some(cosmic::iced::Background::Color(styles::alpha(p.destructive, 0.08))),
                        border: cosmic::iced::Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: styles::alpha(p.destructive, 0.25),
                        },
                        ..Default::default()
                    })),
            );
        }
        if self.offered {
            content = content.push(muted(fl!("spaces-share-offered"), 12.5));
        }
        if let Some(notice) = &self.notice {
            content = content.push(muted(notice.as_str(), 12.5));
        }

        if let Some(view) = &self.view {
            let workspace = &view.workspace;
            let closed = workspace.state != WorkspaceState::Active;
            let deleted = workspace.state == WorkspaceState::Deleted;
            let disabled = self.busy || self.error.is_some();
            let editable = !disabled && !deleted;
            let live = !disabled && !closed;

            // Left column: Instructions + Notes
            let mut detail = Column::new()
                .push(labelled("Name", input("Workspace name", &self.draft.name, Message::Name, editable)))
                .push(labelled("Description", textarea(&self.description, Message::Description, editable)))
                .push(labelled("Instructions", textarea(&self.context, Message::Context, editable)));
            if self.draft_revision != Some(workspace.revision) {
                detail = detail.push(md("Sync latest revision", Btn::Outline, Message::ReviewRevision, !disabled));
            }
            detail = detail.push(
                Row::new()
                    .push(widget::space::horizontal())
                    .push(md(
                        "Save",
                        Btn::Primary,
                        Message::Save,
                        editable
                            && !self.draft.name.trim().is_empty()
                            && self.draft_revision == Some(workspace.revision),
                    )),
            );

            let mut notes = Column::new();
            for note in &view.notes {
                notes = notes.push(divided(
                    Column::new()
                        .push(
                            Row::new()
                                .align_y(Alignment::Center)
                                .push(text(&note.title).size(13.5).font(medium()).width(Length::Fill))
                                .push(
                                    widget::button::custom(lucide(icons::TRASH_2, 13))
                                        .padding([4, 6])
                                        .class(styles::btn(Btn::Ghost))
                                        .on_press_maybe(on(Message::ForgetNote(note.id.clone()), editable)),
                                ),
                        )
                        .push(muted(note.content.as_str(), 12.5)),
                ));
            }
            notes = notes
                .push(input("Note title", &self.note_title, Message::NoteTitle, editable))
                .push(textarea(&self.note_editor, Message::NoteContent, editable))
                .push(
                    Row::new()
                        .push(widget::space::horizontal())
                        .push(md(
                            "Add note",
                            Btn::Outline,
                            Message::AddNote,
                            editable
                                && !self.note_title.trim().is_empty()
                                && !self.note_content.trim().is_empty(),
                        )),
                );

            let left_col = Column::new()
                .spacing(14)
                .width(Length::FillPortion(1))
                .push(card("Context".into(), detail))
                .push(card("Notes".into(), notes));

            // Right column: Files & Folders + Activities
            let mut sources = Column::new().push(
                Row::new()
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(input("File or folder path…", &self.tag_path, Message::TagPath, live))
                    .push(
                        widget::button::custom(lucide(icons::FOLDER, 14))
                            .padding([7, 9])
                            .class(styles::btn(Btn::Outline))
                            .on_press_maybe(on(Message::PickTag(true), live)),
                    )
                    .push(md(
                        "Add",
                        Btn::Primary,
                        Message::Tag,
                        live && (self.tag_path.starts_with('/') || self.tag_path.starts_with("app://")),
                    )),
            );
            if !self.pending_share.is_empty() {
                sources = sources.push(muted(
                    fl!("spaces-share-waiting", count = self.pending_share.len()),
                    12.0,
                ));
            }
            for tag in &view.tags {
                let mut btns = Row::new().spacing(4).align_y(Alignment::Center);
                if matches!(tag.kind, ResourceKind::File) {
                    btns = btns.push(sm("Read".into(), Message::ReadTag(tag.path.clone()), live));
                }
                btns = btns
                    .push(sm("Index".into(), Message::RegisterIndex(tag.id.clone()), live))
                    .push(
                        widget::button::custom(lucide(icons::X, 13))
                            .padding([4, 6])
                            .class(styles::btn(Btn::Ghost))
                            .on_press_maybe(on(Message::RemoveTag(tag.id.clone()), editable)),
                    );
                sources = sources.push(divided(
                    Column::new().push(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(lucide(
                                if matches!(tag.kind, ResourceKind::Directory) {
                                    icons::FOLDER
                                } else {
                                    icons::FILE_TEXT
                                },
                                14,
                            ))
                            .push(text(&tag.path).size(12.5).font(cosmic::iced::Font::MONOSPACE).width(Length::Fill))
                            .push(btns),
                    ),
                ));
            }
            for member in &view.objects {
                let uri = member
                    .object
                    .canonical_uri()
                    .unwrap_or_else(|_| format!("{}/{}", member.object.app_id, member.object.object_type));
                sources = sources.push(divided(
                    Column::new().push(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::FILE_TEXT, 14))
                            .push(text(uri).size(12.5).font(cosmic::iced::Font::MONOSPACE).width(Length::Fill))
                            .push(
                                widget::button::custom(lucide(icons::X, 13))
                                    .padding([4, 6])
                                    .class(styles::btn(Btn::Ghost))
                                    .on_press_maybe(on(Message::RemoveObject(member.id.clone()), editable)),
                            ),
                    ),
                ));
            }
            sources = sources.push(
                Row::new()
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(input("Search files…", &self.query, Message::Query, live))
                    .push(md("Search", Btn::Outline, Message::Search, live && !self.query.trim().is_empty())),
            );
            if let Some(result) = &self.search {
                for hit in &result.hits {
                    sources = sources.push(divided(
                        Column::new()
                            .push(code(hit.path.clone(), 12.5))
                            .push(muted(hit.snippet.as_str(), 12.0))
                            .push(sm("Open".into(), Message::ReadHit(hit.path.clone(), hit.revision.clone()), !disabled)),
                    ));
                }
            }
            if let Some(page) = &self.source {
                let mut column = Column::new()
                    .spacing(6)
                    .push(code(page.path.clone(), 12.5))
                    .push(
                        container(code(page.content.clone(), 12.0))
                            .padding([8, 10])
                            .width(Length::Fill)
                            .class(theme::Container::custom(styles::code_block)),
                    );
                if page.next_offset.is_some() {
                    column = column.push(md("Next page", Btn::Outline, Message::NextSource, live));
                }
                sources = sources.push(column);
            }

            let mut activities = Column::new();
            for id in &view.activity_ids {
                activities = activities.push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            widget::button::custom(text(id.clone()).size(13.0))
                                .padding(0)
                                .class(styles::btn(Btn::Subtle))
                                .on_press(AppMessage::Activities(crate::activities::Message::Open(id.clone()))),
                        )
                        .push(widget::space::horizontal())
                        .push(sm("Detach".into(), Message::DetachActivity(id.clone()), !disabled)),
                );
            }
            activities = activities.push(
                Row::new()
                    .spacing(6)
                    .push(input("Activity ID", &self.activity, Message::Activity, live))
                    .push(md("Attach", Btn::Outline, Message::AttachActivity, live && !self.activity.is_empty())),
            );

            let mut right_col = Column::new()
                .spacing(14)
                .width(Length::FillPortion(1))
                .push(card("Files".into(), sources))
                .push(card("Activities".into(), activities));

            // Compact cross-workspace links card only when another active workspace exists or links exist
            let others: Vec<_> = self
                .records
                .iter()
                .filter(|record| record.id != workspace.id && record.state == WorkspaceState::Active)
                .collect();
            if !others.is_empty() || !workspace.read_links.is_empty() {
                let origin_name = self
                    .origin_id
                    .as_ref()
                    .and_then(|id| others.iter().find(|record| &record.id == id))
                    .map(|record| record.name.clone());
                let mut origin_options = vec![(
                    "Choose workspace".to_string(),
                    AppMessage::Workspaces(Message::OriginId(String::new())),
                )];
                origin_options.extend(others.iter().map(|record| {
                    (
                        record.name.clone(),
                        AppMessage::Workspaces(Message::OriginId(record.id.clone())),
                    )
                }));
                let mut reads = Column::new().push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(dropdown(
                            origin_name,
                            "Choose workspace",
                            origin_options,
                            open("origin"),
                            toggle("origin", live),
                            close.clone(),
                            220.0,
                            false,
                        ))
                        .push(match &self.origin_id {
                            Some(id) => md("Inspect", Btn::Outline, Message::InspectOrigin(id.clone()), live),
                            None => md("Inspect", Btn::Outline, Message::Refresh, false),
                        }),
                );
                if let Some(origin) = &self.origin {
                    for note in &origin.notes {
                        let id = note.id.clone();
                        let mut check = widget::checkbox(self.note_ids.contains(&note.id))
                            .label(note.title.clone())
                            .size(13.0)
                            .text_size(13.0);
                        if !disabled {
                            check = check.on_toggle(move |checked| {
                                AppMessage::Workspaces(Message::ToggleNote(id.clone(), checked))
                            });
                        }
                        reads = reads.push(check);
                    }
                    let tag_label = self
                        .source_tag
                        .as_ref()
                        .and_then(|id| origin.tags.iter().find(|tag| &tag.id == id))
                        .map(|tag| tag.path.clone());
                    let mut tag_options = vec![(
                        "Choose source".to_string(),
                        AppMessage::Workspaces(Message::SourceTag(String::new())),
                    )];
                    tag_options.extend(origin.tags.iter().map(|tag| {
                        (tag.path.clone(), AppMessage::Workspaces(Message::SourceTag(tag.id.clone())))
                    }));
                    reads = reads
                        .push(dropdown(tag_label, "Choose source", tag_options, open("tag"), toggle("tag", !disabled), close.clone(), 300.0, false))
                        .push(
                            Row::new()
                                .spacing(6)
                                .push(input("Exact file path", &self.selected_path, Message::SelectedPath, !disabled))
                                .push(md(
                                    "Add",
                                    Btn::Outline,
                                    Message::AddSelected,
                                    !disabled
                                        && self.source_tag.is_some()
                                        && self.selected_path.starts_with('/')
                                        && self.note_ids.len() + self.selected_sources.len() < 16,
                                )),
                        );
                    let expiry = self.expiry.parse::<i64>().ok().filter(|m| (1..=1440).contains(m));
                    reads = reads
                        .push(
                            Row::new()
                                .spacing(6)
                                .push(input(if self.target_job { "Job ID" } else { "Conversation ID" }, &self.target_id, Message::TargetId, live))
                                .push(md(
                                    "Share",
                                    Btn::Primary,
                                    Message::AllowLink,
                                    live && !self.target_id.is_empty()
                                        && (!self.note_ids.is_empty() || !self.selected_sources.is_empty())
                                        && expiry.is_some(),
                                )),
                        );
                }
                for link in &workspace.read_links {
                    reads = reads.push(divided(
                        Column::new().push(
                            Row::new()
                                .spacing(8)
                                .align_y(Alignment::Center)
                                .push(sm_text(format!("From {} · {} items", link.source_workspace_id, link.note_ids.len() + link.sources.len())))
                                .push(widget::space::horizontal())
                                .push(sm("Revoke".into(), Message::RevokeLink(link.id.clone()), live)),
                        ),
                    ));
                }
                right_col = right_col.push(card("Shared links".into(), reads));
            }

            content = content.push(
                Row::new()
                    .spacing(16)
                    .align_y(Alignment::Start)
                    .push(left_col)
                    .push(right_col),
            );
        } else {
            // Claude Projects / ChatGPT Projects overview: compact create bar + 2-col card grid
            let create_bar = container(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(input("New workspace name…", &self.create_name, Message::CreateName, !self.busy))
                    .push(md_button(
                        Some(icons::PLUS),
                        "Create",
                        Btn::Primary,
                        on(Message::Create, !self.busy && !self.create_name.trim().is_empty()),
                    )),
            )
            .max_width(460);
            content = content.push(create_bar);

            if self.records.is_empty() {
                let empty = Column::new()
                    .spacing(8)
                    .align_x(Alignment::Center)
                    .push(lucide(icons::FOLDER, 24))
                    .push(muted("No workspaces yet", 13.5));
                content = content.push(
                    container(empty)
                        .center_x(Length::Fill)
                        .padding([48, 16])
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::card)),
                );
            } else {
                let mut grid = Column::new().spacing(12).width(Length::Fill);
                for chunk in self.records.chunks(2) {
                    let mut row = Row::new().spacing(12).width(Length::Fill);
                    for record in chunk {
                        let desc = if record.description.trim().is_empty() {
                            "Open workspace".to_string()
                        } else {
                            record.description.trim().to_string()
                        };
                        let mut head = Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::FOLDER, 15))
                            .push(text(&record.name).size(14.5).font(semibold()).width(Length::Fill));
                        if record.state != WorkspaceState::Active {
                            head = head.push(muted(state_label(record.state), 11.5));
                        }
                        let card_btn = widget::button::custom(
                            Column::new()
                                .spacing(6)
                                .push(head)
                                .push(muted(desc, 12.5)),
                        )
                        .width(Length::FillPortion(1))
                        .padding(16)
                        .class(styles::btn(Btn::Outline))
                        .on_press_maybe(on(Message::Select(record.id.clone()), !self.busy));
                        row = row.push(card_btn);
                    }
                    if chunk.len() == 1 {
                        row = row.push(widget::Space::new().width(Length::FillPortion(1)));
                    }
                    grid = grid.push(row);
                }
                content = content.push(grid);
            }
        }

        if let Some(workspace) = &self.delete {
            let check = widget::checkbox(self.delete_confirmed)
                .label(format!("Delete {}", workspace.name))
                .size(13.0)
                .text_size(13.5);
            let check = if self.busy {
                check
            } else {
                check.on_toggle(|checked| AppMessage::Workspaces(Message::DeleteConfirmed(checked)))
            };
            content = content.push(
                container(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(check)
                        .push(widget::space::horizontal())
                        .push(md("Cancel", Btn::Ghost, Message::CancelDelete, !self.busy))
                        .push(md(
                            "Delete",
                            Btn::Destructive,
                            Message::ConfirmDelete,
                            !self.busy && self.delete_confirmed,
                        )),
                )
                .padding([12, 16])
                .width(Length::Fill)
                .class(theme::Container::custom(|theme| {
                    let mut style = styles::card(theme);
                    style.border.color = styles::palette(theme).destructive;
                    style
                })),
            );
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

fn owned<'a>(label: String, small: bool, kind: Btn, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    widget::button::custom(container(text(label).size(13.0).font(medium())).center_y(Length::Fill))
        .height(Length::Fixed(if small { 30.0 } else { 36.0 }))
        .padding([0, if small { 10 } else { 14 }])
        .class(styles::btn(kind))
        .on_press_maybe(on)
        .into()
}
fn state_label(state: WorkspaceState) -> &'static str {
    match state {
        WorkspaceState::Active => "Active",
        WorkspaceState::Archived => "Archived",
        WorkspaceState::Deleted => "Deleted",
    }
}
