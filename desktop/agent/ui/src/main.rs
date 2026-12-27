//! Native Yu OS Agent chat UI.

use std::collections::{HashSet, VecDeque};
use std::env;
use std::str::FromStr;
use std::sync::LazyLock;
use std::time::Duration;

use cosmic::app::{Core, CosmicFlags, Settings, Task};
use cosmic::dbus_activation::Details;
use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::iced::runtime::core::event::wayland::LayerEvent;
use cosmic::iced::runtime::core::event::{PlatformSpecific, wayland};
use cosmic::iced::widget::{operation, scrollable, text_editor};
use cosmic::iced::window::Id as SurfaceId;
use cosmic::iced::{Limits, Subscription, event};
use cosmic::widget::container;
use cosmic::{Application, Element, executor, theme, widget};
use futures::future::AbortHandle;
use serde::{Deserialize, Serialize};
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use tracing::warn;

mod activities;
mod agent_mark;
mod avatar;
mod automations;
mod bridge;
mod bridge_state;
mod dictation;
mod dnd;
mod effects;
mod external;
mod icons;
mod live_stage;
mod live_voice;
mod localize;
mod memory_center;
mod workspaces;
mod queue_panel;
mod overlay;
mod pages;
mod phone_connect;
mod presented;
mod quick_actions;
mod recorder;
mod selectable;
mod session;
mod sse;
mod stream_state;
mod styles;
mod views;
mod voice;
mod voice_text;
mod turn;
mod wake;
mod workspace_share;

use crate::bridge::{
    BridgeEndpoint, ChatAttachment, ChatRequest, ModelsResponse, SessionSummary,
    SessionUpdateRequest, StreamEvent, validate_chat_attachments,
};
use crate::bridge_state::BridgeState;
use crate::live_voice::{LiveVoiceState, LiveVoiceTick};
use crate::overlay::{AppCommand, OverlayActivation, OverlayCommand, OverlayKind, OverlayState};
use crate::session::{HistoryState, LocalSession, SessionState};
use crate::stream_state::{CancelRequest, StreamReduction, StreamState};
use crate::voice::{VoiceMode, VoiceState, VoiceTick};

static EDITOR_ID: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("agent-composer"));
static CHAT_SCROLL_ID: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("agent-transcript"));
static VOICE_SCROLL_ID: LazyLock<widget::Id> =
    LazyLock::new(|| widget::Id::new("agent-voice-transcript"));
static LIVE_INPUT_ID: LazyLock<widget::Id> =
    LazyLock::new(|| widget::Id::new("agent-live-voice-input"));
static SESSION_SEARCH_ID: LazyLock<widget::Id> =
    LazyLock::new(|| widget::Id::new("agent-session-search"));

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Flags {
    pub overlay: bool,
    #[serde(default)]
    pub private_overlay: bool,
    #[serde(default)]
    pub hidden: bool,
    pub voice: bool,
    #[serde(default)]
    pub live_voice: bool,
    #[serde(default)]
    pub temp: bool,
    #[serde(default)]
    pub dictation: bool,
    #[serde(default)]
    pub open_session: Option<String>,
    #[serde(default)]
    pub open_view: Option<String>,
    pub query: Option<String>,
    pub context: Option<String>,
    #[serde(skip)]
    activation: Option<OverlayActivation>,
}

#[derive(Debug, Default)]
pub(crate) struct VoiceHudState {
    pub(crate) prompt: Option<String>,
    pub(crate) min_message_index: usize,
    pub(crate) revealed_chars: usize,
    pub(crate) finished_at: Option<std::time::Instant>,
    pub(crate) copied_at: Option<std::time::Instant>,
    pub(crate) hovered: bool,
    pub(crate) resizing: bool,
    pub(crate) pinned_height: bool,
    pub(crate) pre_resize_size: Option<overlay::VoiceHudSize>,
    /// The revealed part of the reply and its parsed Markdown.
    reply_shown: String,
    pub(crate) reply_markdown: Vec<widget::markdown::Item>,
}

impl VoiceHudState {
    fn clear(&mut self) {
        self.prompt = None;
        self.min_message_index = 0;
        self.revealed_chars = 0;
        self.reply_shown.clear();
        self.reply_markdown.clear();
        self.finished_at = None;
        self.copied_at = None;
        self.hovered = false;
        self.resizing = false;
        self.pinned_height = false;
        self.pre_resize_size = None;
    }

    fn begin_prompt(&mut self, prompt: String, min_message_index: usize) {
        self.prompt = Some(prompt);
        self.min_message_index = min_message_index;
        self.revealed_chars = 0;
        self.reply_shown.clear();
        self.reply_markdown.clear();
        self.finished_at = None;
        self.copied_at = None;
        self.pinned_height = false;
        self.pre_resize_size = None;
    }
}

impl CosmicFlags for Flags {
    type SubCommand = OverlayActivation;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Self::SubCommand> {
        self.activation.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Chat,
    Inbox,
    Automations,
    Phone,
    Settings,
}

#[derive(Debug, Clone)]
pub enum ClipboardPaste {
    Image(ChatAttachment),
    Paths(Vec<std::path::PathBuf>),
    Text(String),
    Error(String),
    Empty,
}

#[derive(Debug, Clone)]
pub enum Message {
    Navigate(Page),
    StartPhonePairing(phone_connect::Action),
    CancelPhonePairing,
    PhoneStatusFetched(Result<phone_connect::Snapshot, String>),
    RemovePhoneApproval(String),
    PhonePairing(phone_connect::Event),
    Pages(pages::Message),
    Automations(automations::Message),
    RunQuickAction(quick_actions::ActionTarget),
    ToggleTheme,
    ToggleTemporaryChat,
    ToggleSidebar,
    ToggleSpacesSection,
    ToggleSessionsSection,
    ToggleSessionSearch,
    ToggleSpace(String),
    HoverSpace(String, bool),
    LeaveSidebar,
    SpaceMenu(Option<String>),
    NewChatIn(String),
    SetChatWorkspace(Option<String>),
    ToggleSessionChildren(String),
    DragWindow,
    SessionMenu(Option<usize>),
    HoverSession(usize, bool),
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    Activities(activities::Message),
    Memory(memory_center::Message),
    Workspaces(workspaces::Message),
    OpenAgent(String),
    ToggleAgentPicker,
    ExternalMenu(Option<&'static str>),
    NewExternalAgentSession(String),
    ExternalAgentsFetched(Result<Vec<yuos_agent_protocol::ExternalAgentInfo>, String>),
    ExternalSessionsFetched(Result<Vec<yuos_agent_protocol::ExternalSession>, String>, Option<String>),
    ExternalEvent(String, yuos_agent_protocol::ExternalEvent),
    ExternalPermission(String, Option<String>),
    ExternalSelectModel(String),
    ExternalSelectMode(String),
    ExternalRemoveQueued(String),
    ExternalActionDone(Result<(), String>),
    Queue(queue_panel::Message),
    QueueTick,
    QueueSubmit,
    QueueEdit(String),
    QueueMove(String, bool),
    QueueSteer(String),
    QueueSendAll,
    QueueRebuilt {
        result: Result<Vec<String>, String>,
        stop: bool,
    },
    OpenActivitySession(String),
    CopyActivityObjectOperation(String),
    CopyActivityContinuity,
    PickActivityContinuityFile,
    EditorAction(text_editor::Action),
    SetPrompt(String),
    AnswerQuestion(String),
    Submit,
    StopStream,
    RetryMessage(usize),
    CopyAssistant(usize),
    CopyText(String),
    CopySelection,
    ClearSelection,
    EndSelectionDrag,
    SystemThemeTick,
    UserProfileLoaded(String, Option<(std::path::PathBuf, Option<std::time::SystemTime>)>),
    ToggleDetails(usize),
    ToggleTools(usize),
    ToggleTasks,
    ToggleToolGroup(usize, String),
    ChatScrolled(scrollable::Viewport),
    ScrollToBottom,
    SetChatFontSize(f32),
    AdjustChatFontSize(f32),
    ResetChatFontSize,
    SetVoiceReply(bool),
    SetAgentAvatar(Option<&'static str>),
    Wake(wake::Event),
    WakeName(String),
    WakeEnabled(bool),
    WakeEnroll,
    WakeCancel,
    WakeDone,
    SetVoiceHudDuration(Option<u64>),
    AttachFile,
    FileAttached(Result<Option<std::path::PathBuf>, String>),
    DragHover(bool),
    DndDropped(Option<dnd::ChatDrop>),
    FileTransferDropped(String),
    PathsDropped(Vec<std::path::PathBuf>),
    DroppedLoaded {
        images: Vec<ChatAttachment>,
        paths: Vec<dnd::AttachedPath>,
        errors: Vec<String>,
    },
    PasteFromClipboard,
    ClipboardPasted(ClipboardPaste),
    RemoveAttachment(usize),
    RemoveAttachedPath(usize),
    ClearAttachments,
    Stream(u64, StreamEvent),
    TransportError(u64, String),
    StreamEnded(u64),
    VoiceReplyFinished { generation: u64, result: Result<(), String> },
    StopVoicePlayback,
    CancelFinished {
        generation: u64,
        result: Result<(), String>,
    },
    EscapePressed,
    FocusSessionSearch,
    LinkClicked(String),
    ToggleMic,
    ToggleLiveVoice,
    LiveVoiceInputChanged(String),
    LiveVoiceSubmit,
    ToggleLiveVoiceSheet,
    LiveVoiceTick,
    LiveVoicePartial {
        generation: u64,
        text: Option<String>,
        sample_count: Option<usize>,
    },
    /// The App opened while the user was still speaking.
    LiveVoiceOpened(Option<String>),
    LiveVoiceAsked {
        prompt: String,
        app: Option<String>,
    },
    LiveVoiceSaid { text: String, accepted: bool },
    LiveVoiceTranscribed {
        generation: u64,
        result: Result<(String, bool, BridgeEndpoint), String>,
    },
    StartVoicePtt,
    StartVoicePttTemporary,
    StartDictation,
    DictationInserted {
        text: String,
        result: Result<(), String>,
    },
    CancelVoice,
    VoiceTick,
    VoiceHudTick,
    VoiceHudHover(bool),
    /// The pointer over the Live Voice character's stage.
    LiveStagePointer(cosmic::iced::Point),
    LiveStagePress,
    LiveStageRelease,
    LiveStageLeft,
    /// An overlay surface got its size from the compositor.
    OverlaySized(cosmic::iced::window::Id, cosmic::iced::Size),
    VoiceHudResizeStart { width: f32, height: f32 },
    VoiceHudResizeUpdate { width: f32, height: f32 },
    VoiceHudResizeEnd { width: f32, height: f32, changed: bool },
    VoiceHudResizeReset,
    AdjustVoiceHudFontSize(f32),
    DismissVoiceHud,
    CopyVoiceReply,
    OpenVoiceInApp,
    VoicePartial {
        generation: u64,
        text: Option<String>,
        sample_count: Option<usize>,
    },
    VoiceFinished {
        generation: u64,
        result: Result<(String, bool, BridgeEndpoint), String>,
    },
    OverlayControl(OverlayCommand),
    AppControl(AppCommand),
    SelectSession(usize),
    OpenArchivedSession(SessionSummary),
    NewSession,
    SessionFilterChanged(String),
    SessionSearchDue(String),
    SessionSearchFetched {
        query: String,
        result: Result<Vec<bridge::SessionSearchHit>, String>,
    },
    ToggleSearchSort,
    BeginRenameSession(usize),
    RenameSessionChanged(String),
    SaveRenamedSession,
    CancelRenameSession,
    ArchiveSession(usize),
    ForkSession(usize),
    ForkFrom(usize),
    AskRewind(Option<usize>),
    Rewind(usize),
    SessionUpdated(Result<SessionSummary, String>),
    SessionForked(Result<SessionSummary, String>),
    SessionReverted {
        prompt: String,
        result: Result<SessionSummary, String>,
    },
    FollowUpQueued {
        prompt: String,
        result: Result<yuos_agent_protocol::TaskStarted, String>,
    },
    RetryHistory,
    SessionsTick,
    SessionsFetched(Result<Vec<SessionSummary>, String>),
    HistoryFetched {
        session_id: String,
        result: Result<yuos_agent_protocol::HistoryResponse, String>,
    },
    ProvisionalResolved {
        session_index: usize,
        session_id: String,
        result: Result<bool, String>,
    },
    ModelsFetched(Result<ModelsResponse, String>),
    Reconnect,
    BridgeTick,
    BridgeConnected(Result<BridgeEndpoint, String>),
    Layer(LayerEvent, SurfaceId),
    OutputAvailable(String, WlOutput),
}

pub struct App {
    core: Core,
    flags: Flags,
    overlay: OverlayState,
    bridge: BridgeState,
    activities: activities::Activities,
    automations: automations::Automations,
    memory: memory_center::MemoryCenter,
    pages: pages::Pages,
    spaces: workspaces::Workspaces,
    external_agents: Vec<yuos_agent_protocol::ExternalAgentInfo>,
    agent_picker_open: bool,
    external_menu: Option<&'static str>,
    queue: queue_panel::QueuePanel,
    sessions: SessionState,
    stream: StreamState,
    input: text_editor::Content,
    attachments: Vec<ChatAttachment>,
    attachment_previews: Vec<Option<cosmic::widget::image::Handle>>,
    attached_paths: Vec<dnd::AttachedPath>,
    dnd_hovered: bool,
    session_filter: String,
    /// The lists changed while they could not be replaced.
    lists_stale: bool,
    /// Content hits for the trimmed filter; kept until a newer query answers.
    session_hits: Vec<bridge::SessionSearchHit>,
    search_newest: bool,
    tasks_open: bool,
    rewind_confirm: Option<usize>,
    renaming_session: Option<usize>,
    rename_session_title: String,
    queued_followups: usize,
    queue_tail_task_id: Option<String>,
    queue_pending: bool,
    pending_followups: VecDeque<(String, Vec<ChatAttachment>, bool)>,
    in_flight_followup: Option<String>,
    /// The click that leaves the open chat, repeated once its Job exists.
    leaving: Option<Message>,
    auto_scroll: bool,
    chat_font_size: f32,
    voice_prefs: overlay::VoicePrefs,
    error: Option<String>,
    voice: VoiceState,
    live_voice: LiveVoiceState,
    pub(crate) wake: wake::WakeState,
    last_live_stopped_by_ptt: Option<std::time::Instant>,
    opening_heard_app: bool,
    heard_app: Option<String>,
    /// Said while the task works, and not handed to it yet.
    unsaid: Vec<String>,
    live_input: String,
    live_sheet_expanded: bool,
    /// When the Live Voice reply was last worked on or spoken.
    live_replied_at: Option<std::time::Instant>,
    voice_hud: VoiceHudState,
    voice_reply_generation: Option<u64>,
    voice_reply_text: voice_text::SentenceAggregator,
    voice_reply_sender: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    voice_reply_emitted: bool,
    voice_reply_task_id: Option<String>,
    voice_reply_spoken: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    voice_playback_abort: Option<AbortHandle>,
    /// The spoken reply waits while the user speaks over it.
    voice_hold: tokio::sync::watch::Sender<bool>,
    page: Page,
    phone_connect: phone_connect::State,
    phone_approvals: Vec<phone_connect::Approval>,
    phone_pair_abort: Option<AbortHandle>,
    sidebar_open: bool,
    spaces_open: bool,
    expanded_spaces: HashSet<String>,
    hovered_space: Option<String>,
    space_menu: Option<String>,
    sessions_open: bool,
    session_search_open: bool,
    collapsed_sessions: HashSet<String>,
    session_menu: Option<usize>,
    hovered_session: Option<usize>,
    hostname: String,
    user_avatar: Option<cosmic::widget::image::Handle>,
    avatar_cache: Option<(std::path::PathBuf, Option<std::time::SystemTime>)>,
    last_system_dark: Option<bool>,
    config_mtime: (Option<std::time::SystemTime>, Option<std::time::SystemTime>),
    text_selection: selectable::Selection,
    pending_open_session: Option<String>,
}

impl Application for App {
    type Executor = executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = "com.yuos.Agent";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, flags: Flags) -> (Self, Task<Message>) {
        core.window.show_headerbar = false;
        core.window.content_container = false;
        core.window.show_close = false;
        core.window.show_maximize = false;
        core.window.show_minimize = false;
        let (user_name, avatar_cache) = resolve_user_profile();
        let user_avatar = avatar_cache
            .as_ref()
            .map(|(path, _)| cosmic::widget::image::Handle::from_path(path));
        let initial_dark = detect_system_dark_mode();
        let mut app = Self {
            core,
            flags: flags.clone(),
            overlay: OverlayState::new(
                flags.overlay && !flags.hidden,
                flags.context.clone(),
                flags.query.is_some(),
            ),
            bridge: BridgeState::connecting(),
            activities: activities::Activities::default(),
            automations: automations::Automations::default(),
            memory: memory_center::MemoryCenter::default(),
            pages: pages::Pages::default(),
            spaces: workspaces::Workspaces::default(),
            external_agents: Vec::new(),
            agent_picker_open: false,
            external_menu: None,
            queue: queue_panel::QueuePanel::default(),
            sessions: SessionState::default(),
            stream: StreamState::default(),
            input: text_editor::Content::with_text(flags.query.as_deref().unwrap_or_default()),
            attachments: Vec::new(),
            attachment_previews: Vec::new(),
            attached_paths: Vec::new(),
            dnd_hovered: false,
            session_filter: String::new(),
            lists_stale: false,
            session_hits: Vec::new(),
            search_newest: false,
            tasks_open: false,
            rewind_confirm: None,
            renaming_session: None,
            rename_session_title: String::new(),
            queued_followups: 0,
            queue_tail_task_id: None,
            queue_pending: false,
            pending_followups: VecDeque::new(),
            in_flight_followup: None,
            leaving: None,
            auto_scroll: true,
            chat_font_size: load_chat_font_size(),
            voice_prefs: overlay::load_voice_prefs(),
            error: None,
            voice: VoiceState::default(),
            live_voice: LiveVoiceState::default(),
            wake: wake::WakeState::load(),
            last_live_stopped_by_ptt: None,
            opening_heard_app: false,
            heard_app: None,
            unsaid: Vec::new(),
            live_input: String::new(),
            live_sheet_expanded: false,
            live_replied_at: None,
            voice_hud: VoiceHudState::default(),
            voice_reply_generation: None,
            voice_reply_text: voice_text::SentenceAggregator::default(),
            voice_reply_sender: None,
            voice_reply_emitted: false,
            voice_reply_task_id: None,
            voice_reply_spoken: Default::default(),
            voice_hold: Default::default(),
            voice_playback_abort: None,
            page: Page::Chat,
            phone_connect: phone_connect::State::default(),
            phone_approvals: Vec::new(),
            phone_pair_abort: None,
            sidebar_open: true,
            spaces_open: true,
            expanded_spaces: HashSet::new(),
            hovered_space: None,
            space_menu: None,
            sessions_open: true,
            session_search_open: false,
            collapsed_sessions: HashSet::new(),
            session_menu: None,
            hovered_session: None,
            hostname: user_name,
            user_avatar,
            avatar_cache,
            last_system_dark: initial_dark,
            config_mtime: detect_agent_config_mtime(),
            text_selection: selectable::Selection::default(),
            pending_open_session: flags.open_session.clone(),
        };
        let mut tasks = vec![effects::connect_bridge()];
        if let Some(is_dark) = initial_dark {
            tasks.push(cosmic::command::set_theme(if is_dark {
                cosmic::Theme::dark()
            } else {
                cosmic::Theme::light()
            }));
        }
        if let Some(view) = flags.open_view.as_deref() {
            if let Some(rest) = view.strip_prefix("automations:") {
                app.page = Page::Automations;
                let _ = app.automations.focus_job(Some(rest.to_string()), None);
            } else {
                match view {
                    "automations" => app.page = Page::Automations,
                    "inbox" => app.page = Page::Inbox,
                    "memory" => tasks.push(Task::done(cosmic::Action::App(Message::Memory(
                        memory_center::Message::Show,
                    )))),
                    "workspaces" => tasks.push(Task::done(cosmic::Action::App(Message::Workspaces(
                        workspaces::Message::Show,
                    )))),
                    "activities" => tasks.push(Task::done(cosmic::Action::App(Message::Activities(
                        activities::Message::Show,
                    )))),
                    _ => {}
                }
            }
        }
        if flags.overlay {
            if !flags.hidden {
                let kind = if flags.dictation {
                    OverlayKind::Dictation
                } else if flags.live_voice {
                    OverlayKind::LiveVoice
                } else {
                    OverlayKind::Voice
                };
                if kind != OverlayKind::Voice || !app.overlay.refresh_panel_anchor() {
                    tasks.push(app.overlay.open_kind(kind));
                }
            }
        } else {
            tasks.push(focus_editor());
        }
        if flags.dictation {
            tasks.push(Task::done(cosmic::Action::App(Message::StartDictation)));
        } else if flags.live_voice {
            tasks.push(Task::done(cosmic::Action::App(Message::ToggleLiveVoice)));
        } else if flags.voice && flags.temp {
            tasks.push(Task::done(cosmic::Action::App(Message::StartVoicePttTemporary)));
        } else if flags.voice {
            tasks.push(Task::done(cosmic::Action::App(Message::StartVoicePtt)));
        }
        #[cfg(debug_assertions)]
        {
            if env::var("YUOS_SHOT_SCHEME").as_deref() == Ok("light") {
                tasks.push(cosmic::command::set_theme(cosmic::Theme::light()));
            }
            let shot_page = match env::var("YUOS_SHOT_PAGE").unwrap_or_default().as_str() {
                "inbox" => Some(Message::Navigate(Page::Inbox)),
                "automations" => Some(Message::Navigate(Page::Automations)),
                "settings" => Some(Message::Navigate(Page::Settings)),
                "activities" => Some(Message::Activities(activities::Message::Show)),
                "memory" => Some(Message::Memory(memory_center::Message::Show)),
                "workspaces" => Some(Message::Workspaces(workspaces::Message::Show)),
                _ => None,
            };
            if let Some(message) = shot_page {
                tasks.push(Task::done(cosmic::Action::App(message)));
            }
        }
        (app, Task::batch(tasks))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = (|| -> Task<Message> {
        if matches!(
            message,
            Message::SelectSession(_)
                | Message::OpenArchivedSession(_)
                | Message::NewSession
                | Message::NewExternalAgentSession(_)
                | Message::ToggleTemporaryChat
                | Message::NewChatIn(_)
                | Message::Activities(activities::Message::Show)
                | Message::Memory(memory_center::Message::Show)
                | Message::Workspaces(workspaces::Message::Show | workspaces::Message::Select(_))
        ) {
            self.page = Page::Chat;
            self.session_menu = None;
            self.text_selection.clear();
        }
        if matches!(
            message,
            Message::BeginRenameSession(_) | Message::ArchiveSession(_) | Message::ForkSession(_)
        ) {
            self.session_menu = None;
        }
        match message {
            Message::Navigate(page) => {
                self.activities.hide();
                self.memory.hide();
                self.spaces.hide();
                self.session_menu = None;
                self.page = page;
                if page == Page::Settings {
                    self.voice_prefs = overlay::load_voice_prefs();
                    avatar::set_scale(overlay::monitor_scale());
                }
                if page == Page::Phone && self.phone_pair_abort.is_none() {
                    self.phone_connect = phone_connect::State::Checking;
                    phone_connect::status_task()
                } else if page == Page::Phone {
                    Task::none()
                } else if page == Page::Automations {
                    self.automations.load(self.bridge.endpoint().cloned())
                } else {
                    self.pages.load(page, self.bridge.endpoint().cloned())
                }
            }
            Message::StartPhonePairing(action) => {
                if self.phone_pair_abort.is_some() {
                    return Task::none();
                }
                let (abort, registration) = AbortHandle::new_pair();
                self.phone_pair_abort = Some(abort);
                self.phone_connect = phone_connect::State::Starting(action);
                phone_connect::pair_task(action, registration)
            }
            Message::CancelPhonePairing => {
                if let Some(abort) = self.phone_pair_abort.take() {
                    abort.abort();
                }
                self.phone_connect = phone_connect::State::Checking;
                phone_connect::status_task()
            }
            Message::RemovePhoneApproval(id) => phone_connect::remove_approval_task(id),
            Message::PhoneStatusFetched(result) => {
                if self.phone_pair_abort.is_none() {
                    match result {
                        Ok(snapshot) => {
                            self.phone_connect = snapshot.state;
                            self.phone_approvals = snapshot.approvals;
                        }
                        Err(error) => self.phone_connect = phone_connect::State::Failed(error),
                    }
                }
                Task::none()
            }
            Message::PhonePairing(event) => {
                if self.phone_pair_abort.is_none()
                    || self.phone_connect.action() != Some(event.action())
                {
                    return Task::none();
                }
                match event {
                    phone_connect::Event::Qr { action, uri } => {
                        self.phone_connect = phone_connect::State::WaitingForScan { action, uri };
                    }
                    phone_connect::Event::Claimed { action } => {
                        if let phone_connect::State::WaitingForScan {
                            action: current_action,
                            uri,
                        } = &self.phone_connect
                        {
                            if *current_action == action {
                                self.phone_connect = phone_connect::State::WaitingForPhone {
                                    action,
                                    uri: uri.clone(),
                                };
                            }
                        }
                    }
                    phone_connect::Event::Finished { result, .. } => {
                        self.phone_pair_abort = None;
                        self.phone_connect = match result {
                            Ok(outcome) => phone_connect::State::Connected { name: outcome.name },
                            Err(error) => phone_connect::State::Failed(error),
                        };
                    }
                }
                Task::none()
            }
            Message::Pages(message) => self.pages.update(message, self.bridge.endpoint().cloned()),
            Message::Automations(message) => {
                self.automations.update(message, self.bridge.endpoint().cloned())
            }
            Message::RunQuickAction(target) => self.run_quick_action(target),
            Message::ToggleTheme => cosmic::command::set_theme(if theme::active().theme_type.is_dark() {
                cosmic::Theme::light()
            } else {
                cosmic::Theme::dark()
            }),
            Message::ToggleTemporaryChat => {
                let temporary = self.sessions.is_active_temporary();
                let Some(leave) = self.leave_chat(Message::ToggleTemporaryChat) else {
                    return Task::none();
                };
                if temporary {
                    self.sessions.discard_temporary();
                } else {
                    self.sessions.new_temporary_session();
                }
                self.input = text_editor::Content::new();
                self.clear_attachments();
                Task::batch([leave, focus_editor(), self.snap_bottom()])
            }
            Message::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                Task::none()
            }
            Message::ToggleSpacesSection => {
                self.spaces_open = !self.spaces_open;
                Task::none()
            }
            Message::ToggleSpace(id) => {
                if !self.expanded_spaces.remove(&id) {
                    self.expanded_spaces.insert(id);
                }
                Task::none()
            }
            Message::LeaveSidebar => {
                self.hovered_session = None;
                self.hovered_space = None;
                Task::none()
            }
            Message::HoverSpace(id, inside) => {
                if inside {
                    self.hovered_space = Some(id);
                } else if self.hovered_space.as_ref() == Some(&id) {
                    self.hovered_space = None;
                }
                Task::none()
            }
            Message::SpaceMenu(id) => {
                self.space_menu = if self.space_menu == id { None } else { id };
                Task::none()
            }
            Message::NewChatIn(workspace) => {
                self.expanded_spaces.insert(workspace.clone());
                self.new_chat(Some(workspace))
            }
            Message::SetChatWorkspace(workspace) => {
                self.external_menu = None;
                if let Some(id) = &workspace {
                    self.expanded_spaces.insert(id.clone());
                }
                if let Some(session) = self.sessions.active_mut() {
                    session.workspace_id = workspace;
                }
                focus_editor()
            }
            Message::ToggleSessionsSection => {
                self.sessions_open = !self.sessions_open;
                Task::none()
            }
            Message::ToggleSessionSearch => {
                self.session_search_open = !self.session_search_open;
                self.session_filter.clear();
                self.session_hits.clear();
                if !self.session_search_open {
                    return Task::none();
                }
                self.sessions_open = true;
                operation::focus(SESSION_SEARCH_ID.clone())
            }
            Message::ToggleSessionChildren(id) => {
                if !self.collapsed_sessions.remove(&id) {
                    self.collapsed_sessions.insert(id);
                }
                Task::none()
            }
            Message::OpenAgent(id) => self.select_and_load_remote_session(id, String::new()),
            Message::ToggleAgentPicker => {
                self.agent_picker_open = !self.agent_picker_open;
                match (self.agent_picker_open, self.bridge.endpoint().cloned()) {
                    (true, Some(endpoint)) => effects::external_agents_task(endpoint),
                    _ => Task::none(),
                }
            }
            Message::NewExternalAgentSession(agent) => {
                self.agent_picker_open = false;
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    self.error = Some(fl!("bridge-offline"));
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let created = external::create_session(endpoint.clone(), agent).await?;
                        let sessions = external::list_sessions(endpoint).await?;
                        Ok::<_, anyhow::Error>((sessions, created.id))
                    },
                    |result| match result {
                        Ok((sessions, id)) => cosmic::Action::App(Message::ExternalSessionsFetched(Ok(sessions), Some(id))),
                        Err(error) => cosmic::Action::App(Message::ExternalActionDone(Err(format!("{error:#}")))),
                    },
                )
            }
            Message::ExternalMenu(menu) => {
                self.external_menu = menu;
                Task::none()
            }
            Message::ExternalAgentsFetched(result) => {
                if let Ok(agents) = result {
                    self.external_agents = agents;
                }
                Task::none()
            }
            Message::ExternalSessionsFetched(result, select) => {
                let sessions = match result {
                    Ok(sessions) => sessions,
                    Err(error) => {
                        warn!(%error, "listing external agent sessions failed");
                        return Task::none();
                    }
                };
                let select =
                    select.or_else(|| self.pending_open_session.take_if(|id| external::is_session_id(id)));
                let previous = self.sessions.active_index();
                let Some(index) = self.sessions.merge_external(sessions, select.as_deref()) else {
                    return Task::none();
                };
                self.sessions.select(previous);
                self.update(Message::SelectSession(index))
            }
            Message::ExternalEvent(id, event) => {
                let active = self.active_session().and_then(|session| session.external_id()) == Some(id.as_str());
                if self.sessions.apply_external(&id, event) && active {
                    self.snap_bottom()
                } else {
                    Task::none()
                }
            }
            Message::ExternalPermission(request_id, option_id) => self.external_action(
                reqwest::Method::POST,
                "permission".into(),
                Some(serde_json::json!({"request_id": request_id, "option_id": option_id})),
            ),
            Message::ExternalSelectModel(value) => {
                self.external_menu = None;
                self.external_action(
                reqwest::Method::POST,
                "model".into(),
                Some(serde_json::json!({"value": value})),
            )
            }
            Message::ExternalSelectMode(value) => {
                self.external_menu = None;
                self.external_action(
                reqwest::Method::POST,
                "mode".into(),
                Some(serde_json::json!({"value": value})),
            )
            }
            Message::ExternalRemoveQueued(prompt_id) => {
                self.external_action(reqwest::Method::DELETE, format!("queue/{prompt_id}"), None)
            }
            Message::ExternalActionDone(result) => {
                if let Err(error) = result {
                    self.error = Some(error);
                }
                Task::none()
            }
            Message::DragWindow => match self.core.main_window_id() {
                Some(id) => cosmic::command::drag(id),
                None => Task::none(),
            },
            Message::MinimizeWindow => match self.core.main_window_id() {
                Some(id) => cosmic::command::minimize(id),
                None => Task::none(),
            },
            Message::ToggleMaximizeWindow => match self.core.main_window_id() {
                Some(id) => cosmic::command::toggle_maximize(id),
                None => Task::none(),
            },
            Message::CloseWindow => {
                self.live_voice.stop();
                self.cancel_voice_reply();
                if let Some(abort) = self.phone_pair_abort.take() {
                    abort.abort();
                }
                Task::done(cosmic::Action::Cosmic(cosmic::app::Action::Close))
            }
            Message::HoverSession(index, inside) => {
                if inside {
                    self.hovered_session = Some(index);
                } else if self.hovered_session == Some(index) {
                    self.hovered_session = None;
                }
                Task::none()
            }
            Message::SessionMenu(index) => {
                self.session_menu = if self.session_menu == index { None } else { index };
                Task::none()
            }
            Message::Workspaces(message) => self.update_workspaces(message),
            Message::Queue(message) => {
                let is_loaded = matches!(message, queue_panel::Message::Loaded(..));
                let task = self.queue.update(message, self.bridge.endpoint().cloned());
                if is_loaded && self.stream.is_active() {
                    self.queued_followups = self.queue.count();
                    if !self.queue_pending {
                        self.queue_tail_task_id = self
                            .queue
                            .tail_task_id()
                            .or_else(|| self.stream.task_id().map(str::to_string));
                    }
                }
                task
            }
            Message::QueueTick => self.queue.update(queue_panel::Message::Poll(self.stream.task_id().map(str::to_string)),self.bridge.endpoint().cloned()),
            Message::QueueSubmit => self.queue_submit(),
            Message::QueueEdit(id) => {
                let Some(prompt) = self.queued_prompt(&id) else {
                    return Task::none();
                };
                let draft = self.input.text().trim().to_string();
                self.input = text_editor::Content::with_text(&if draft.is_empty() {
                    prompt
                } else {
                    format!("{prompt}\n\n{draft}")
                });
                let cancel = self.queue.update(
                    queue_panel::Message::Cancel(id),
                    self.bridge.endpoint().cloned(),
                );
                Task::batch([cancel, focus_editor()])
            }
            Message::QueueMove(id, up) => {
                let mut prompts = self.queued_prompts();
                let Some(index) = self.queue.tasks().iter().position(|task| task.id == id) else {
                    return Task::none();
                };
                let other = if up { index.checked_sub(1) } else { Some(index + 1) };
                let Some(other) = other.filter(|other| *other < prompts.len()) else {
                    return Task::none();
                };
                prompts.swap(index, other);
                self.rebuild_queue(prompts, Vec::new(), false)
            }
            Message::QueueSteer(id) => {
                let mut prompts = self.queued_prompts();
                let Some(index) = self.queue.tasks().iter().position(|task| task.id == id) else {
                    return Task::none();
                };
                let steered = prompts.remove(index);
                prompts.insert(0, steered);
                self.rebuild_queue(prompts, Vec::new(), true)
            }
            Message::QueueSendAll => {
                let combined = self.queued_prompts().join("\n\n");
                self.rebuild_queue(vec![combined], Vec::new(), false)
            }
            Message::QueueRebuilt { result, stop } => {
                self.queue_pending = false;
                let poll = Task::done(cosmic::Action::App(Message::QueueTick));
                match result {
                    Ok(ids) => {
                        self.queued_followups = ids.len();
                        self.queue_tail_task_id = ids
                            .last()
                            .cloned()
                            .or_else(|| self.stream.task_id().map(str::to_string));
                        let stop = if stop { self.stop_stream() } else { Task::none() };
                        Task::batch([stop, poll, self.flush_pending_followup()])
                    }
                    Err(error) => {
                        self.error = Some(error);
                        poll
                    }
                }
            }
            Message::Memory(message) => {
                if self.flags.overlay { return Task::none(); }
                if matches!(message, memory_center::Message::Show) { self.activities.hide();self.spaces.hide(); }
                self.memory.update(message, self.bridge.endpoint().cloned())
            }
            Message::Activities(message) => self.update_activities(message),
            Message::OpenActivitySession(id) => self.open_activity_session(id),
            Message::CopyActivityObjectOperation(reference) => {
                if self.flags.overlay || !self.activities.is_visible() {
                    return Task::none();
                }
                match self.activities.object_operation_text(&reference) {
                    Some(description) => cosmic::iced::clipboard::write(description),
                    None => Task::none(),
                }
            }
            Message::PickActivityContinuityFile => {
                if self.flags.overlay || !self.activities.is_visible() {
                    return Task::none();
                }
                Task::perform(
                    async {
                        let response = match cosmic::dialog::file_chooser::open::Dialog::new()
                            .title(fl!("activity-continuity-file"))
                            .open_file()
                            .await
                        {
                            Ok(response) => response,
                            Err(cosmic::dialog::file_chooser::Error::Cancelled) => return None,
                            Err(error) => return Some(Err(error.to_string())),
                        };
                        let path = response.url().to_file_path().map_err(|_| fl!("file-path-invalid"));
                        Some(path.and_then(|path| {
                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            std::fs::read_to_string(&path).map(|content| (name, content)).map_err(|e| e.to_string())
                        }))
                    },
                    |result| match result {
                        Some(result) => cosmic::Action::App(Message::Activities(activities::Message::Continuity(
                            activities::ContinuityMessage::File(result),
                        ))),
                        None => cosmic::Action::None,
                    },
                )
            }
            Message::CopyActivityContinuity => {                if self.flags.overlay || !self.activities.is_visible() {
                    return Task::none();
                }
                match self.activities.continuity_copy_text() {
                    Some(document) => cosmic::iced::clipboard::write(document),
                    None => Task::none(),
                }
            }
            Message::EditorAction(action) => {
                self.text_selection.clear();
                if !self.voice.is_active() {
                    self.input.perform(action);
                }
                Task::none()
            }
            Message::SetPrompt(prompt) => {
                self.input = text_editor::Content::with_text(&prompt);
                focus_editor()
            }
            Message::Submit => self.submit(false),
            Message::AnswerQuestion(answer) => {
                self.input = text_editor::Content::with_text(&answer);
                self.submit(false)
            }
            Message::StopStream if self.active_session().is_some_and(|session| session.external.is_some()) => {
                self.external_action(reqwest::Method::POST, "cancel".into(), None)
            }
            Message::StopStream => self.stop_stream(),
            Message::RetryMessage(message_index) => {
                let Some((prefix, prompt, context, title)) =
                    self.sessions.retry_branch(message_index)
                else {
                    return Task::none();
                };
                self.sessions.retry_session(prefix, context, title);
                self.input = text_editor::Content::with_text(&prompt);
                self.submit(false)
            }
            Message::CopyAssistant(index) => {
                let Some(content) = self
                    .active_session()
                    .and_then(|session| session.messages.get(index))
                    .map(|message| message.content.clone())
                    .filter(|content| !content.is_empty())
                else {
                    return Task::none();
                };
                write_clipboard(content)
            }
            Message::CopyText(content) => {
                if content.is_empty() {
                    Task::none()
                } else {
                    write_clipboard(content)
                }
            }
            Message::CopySelection => {
                if let Some(content) = self.text_selection.collect_text() {
                    if self.overlay.is_voice_hud() {
                        self.voice_hud.copied_at = Some(std::time::Instant::now());
                    }
                    write_clipboard(content)
                } else {
                    Task::none()
                }
            }
            Message::ClearSelection => {
                self.text_selection.clear();
                Task::none()
            }
            Message::EndSelectionDrag => {
                self.text_selection.end_drag();
                Task::none()
            }
            Message::SystemThemeTick => {
                let mut tasks = Vec::new();
                tasks.push(Task::perform(
                    async {
                        tokio::task::spawn_blocking(resolve_user_profile)
                            .await
                            .ok()
                    },
                    |res| match res {
                        Some((name, avatar_info)) => {
                            cosmic::Action::App(Message::UserProfileLoaded(name, avatar_info))
                        }
                        None => cosmic::Action::None,
                    },
                ));
                if let Some(is_dark) = detect_system_dark_mode()
                    && self.last_system_dark != Some(is_dark)
                {
                    self.last_system_dark = Some(is_dark);
                    tasks.push(cosmic::command::set_theme(if is_dark {
                        cosmic::Theme::dark()
                    } else {
                        cosmic::Theme::light()
                    }));
                }
                let next_config_mtime = detect_agent_config_mtime();
                if next_config_mtime != self.config_mtime {
                    self.config_mtime = next_config_mtime;
                    if let Some(endpoint) = self.bridge.endpoint().cloned() {
                        tasks.push(effects::fetch_models_task(endpoint));
                    }
                }
                Task::batch(tasks)
            }
            Message::UserProfileLoaded(name, avatar_info) => {
                self.hostname = name;
                if self.avatar_cache != avatar_info {
                    self.user_avatar = avatar_info
                        .as_ref()
                        .map(|(path, _)| cosmic::widget::image::Handle::from_path(path));
                    self.avatar_cache = avatar_info;
                }
                Task::none()
            }
            Message::ToggleDetails(index) => {
                if let Some(message) = self
                    .sessions
                    .active_mut()
                    .and_then(|session| session.messages.get_mut(index))
                {
                    message.details_open = !message.details_open;
                }
                Task::none()
            }
            Message::ToggleTools(index) => {
                if let Some(message) = self
                    .sessions
                    .active_mut()
                    .and_then(|session| session.messages.get_mut(index))
                {
                    message.tools_open = !message.tools_open;
                }
                Task::none()
            }
            Message::ToggleTasks => {
                self.tasks_open = !self.tasks_open;
                Task::none()
            }
            Message::ToggleToolGroup(index, name) => {
                if let Some(message) = self
                    .sessions
                    .active_mut()
                    .and_then(|session| session.messages.get_mut(index))
                {
                    if !message.expanded_tool_groups.remove(&name) {
                        message.expanded_tool_groups.insert(name);
                    }
                }
                Task::none()
            }
            Message::ChatScrolled(viewport) => {
                let max_y =
                    (viewport.content_bounds().height - viewport.bounds().height).max(0.0);
                if max_y <= 1.0 {
                    self.auto_scroll = true;
                } else {
                    let dist = max_y - viewport.absolute_offset().y;
                    self.auto_scroll = dist <= 48.0;
                }
                Task::none()
            }
            Message::ScrollToBottom => self.snap_bottom(),
            Message::SetChatFontSize(size) => {
                self.set_chat_font_size(size);
                Task::none()
            }
            Message::AdjustChatFontSize(delta) => {
                self.set_chat_font_size(self.chat_font_size + delta);
                Task::none()
            }
            Message::ResetChatFontSize => {
                self.set_chat_font_size(DEFAULT_CHAT_FONT_SIZE);
                Task::none()
            }
            Message::SetVoiceReply(enabled) => {
                if self.voice_prefs.voice_reply != enabled {
                    self.voice_prefs.voice_reply = enabled;
                    overlay::save_voice_prefs(self.voice_prefs);
                }
                if !enabled {
                    self.cancel_voice_reply();
                }
                Task::none()
            }
            Message::Wake(event) => match event {
                wake::Event::Wake => {
                    if self.live_voice.needs_tick() {
                        return Task::none();
                    }
                    play_system_sound("agent", "0.80");
                    self.start_live_voice()
                }
                wake::Event::Failed(error) => {
                    self.wake.failed(error);
                    Task::none()
                }
                event => {
                    self.wake.enrollment_event(event);
                    Task::none()
                }
            },
            Message::WakeName(name) => {
                self.wake.set_draft(name);
                Task::none()
            }
            Message::WakeEnabled(enabled) => {
                self.wake.set_enabled(enabled);
                Task::none()
            }
            Message::WakeEnroll => {
                self.wake.start_enrollment();
                Task::none()
            }
            Message::WakeCancel => {
                self.wake.cancel_enrollment();
                Task::none()
            }
            Message::WakeDone => {
                self.wake.dismiss_finished();
                Task::none()
            }
            Message::SetAgentAvatar(avatar) => {
                if self.voice_prefs.avatar != avatar {
                    self.voice_prefs.avatar = avatar;
                    overlay::save_voice_prefs(self.voice_prefs);
                }
                Task::none()
            }
            Message::SetVoiceHudDuration(duration_secs) => {
                if self.voice_prefs.hud_duration_secs != duration_secs {
                    self.voice_prefs.hud_duration_secs = duration_secs;
                    overlay::save_voice_prefs(self.voice_prefs);
                }
                Task::none()
            }
            Message::AttachFile => {
                self.overlay.set_file_picker_open(true);
                Task::perform(
                    async {
                        let dialog = cosmic::dialog::file_chooser::open::Dialog::new()
                            .title(fl!("attach-file"));
                        match dialog.open_file().await {
                            Ok(response) => response
                                .url()
                                .to_file_path()
                                .map(Some)
                                .map_err(|_| fl!("attachment-error")),
                            Err(cosmic::dialog::file_chooser::Error::Cancelled) => Ok(None),
                            Err(error) => Err(error.to_string()),
                        }
                    },
                    |result| cosmic::Action::App(Message::FileAttached(result)),
                )
            }
            Message::FileAttached(Ok(Some(path))) => {
                self.overlay.set_file_picker_open(false);
                Task::done(cosmic::Action::App(Message::PathsDropped(vec![path])))
            }
            Message::FileAttached(Ok(None)) => {
                self.overlay.set_file_picker_open(false);
                focus_editor()
            }
            Message::FileAttached(Err(error)) => {
                self.overlay.set_file_picker_open(false);
                self.error = Some(format!("{}: {error}", fl!("attachment-error")));
                Task::none()
            }
            Message::DragHover(hovered) => {
                self.dnd_hovered = hovered;
                Task::none()
            }
            Message::DndDropped(payload) => {
                self.dnd_hovered = false;
                let Some(payload) = payload else {
                    return Task::none();
                };
                match payload {
                    dnd::ChatDrop::Paths(paths) => {
                        Task::done(cosmic::Action::App(Message::PathsDropped(paths)))
                    }
                    dnd::ChatDrop::Image { name, bytes } => {
                        match ChatAttachment::from_bytes(name, &bytes) {
                            Ok(att) => self.try_push_attachment(att),
                            Err(err) => {
                                self.error = Some(format!("{}: {err}", fl!("attachment-error")));
                            }
                        }
                        focus_editor()
                    }
                    dnd::ChatDrop::Text(text) => {
                        if !text.is_empty() && !self.voice.is_active() {
                            self.input.perform(text_editor::Action::Edit(
                                text_editor::Edit::Paste(std::sync::Arc::new(text)),
                            ));
                        }
                        focus_editor()
                    }
                }
            }
            Message::FileTransferDropped(key) => {
                self.dnd_hovered = false;
                cosmic::command::file_transfer_receive(key).map(|res| match res {
                    Ok(paths) => cosmic::Action::App(Message::PathsDropped(
                        paths.into_iter().map(std::path::PathBuf::from).collect(),
                    )),
                    Err(err) => cosmic::Action::App(Message::FileAttached(Err(err.to_string()))),
                })
            }
            Message::PathsDropped(paths) => {
                self.dnd_hovered = false;
                if paths.is_empty() {
                    return Task::none();
                }
                Task::perform(dnd::load_dropped_paths(paths), |(images, paths, errors)| {
                    cosmic::Action::App(Message::DroppedLoaded {
                        images,
                        paths,
                        errors,
                    })
                })
            }
            Message::DroppedLoaded {
                images,
                paths,
                errors,
            } => {
                for image in images {
                    self.try_push_attachment(image);
                }
                for item in paths {
                    if !self
                        .attached_paths
                        .iter()
                        .any(|existing| existing.path == item.path)
                    {
                        self.attached_paths.push(item);
                    }
                }
                if !errors.is_empty() {
                    self.error = Some(errors.join("\n"));
                } else {
                    self.error = None;
                }
                focus_editor()
            }
            Message::PasteFromClipboard => {
                if self.voice.is_active() {
                    return Task::none();
                }
                Task::perform(read_clipboard_paste(), |paste| {
                    cosmic::Action::App(Message::ClipboardPasted(paste))
                })
            }
            Message::ClipboardPasted(ClipboardPaste::Image(attachment)) => {
                self.try_push_attachment(attachment);
                focus_editor()
            }
            Message::ClipboardPasted(ClipboardPaste::Paths(paths)) => {
                Task::done(cosmic::Action::App(Message::PathsDropped(paths)))
            }
            Message::ClipboardPasted(ClipboardPaste::Text(text)) => {
                if !text.is_empty() && !self.voice.is_active() {
                    self.input.perform(text_editor::Action::Edit(
                        text_editor::Edit::Paste(std::sync::Arc::new(text)),
                    ));
                }
                Task::none()
            }
            Message::ClipboardPasted(ClipboardPaste::Error(error)) => {
                self.error = Some(format!("{}: {error}", fl!("attachment-error")));
                focus_editor()
            }
            Message::ClipboardPasted(ClipboardPaste::Empty) => Task::none(),
            Message::RemoveAttachment(index) => {
                if index < self.attachments.len() {
                    self.attachments.remove(index);
                    if index < self.attachment_previews.len() {
                        self.attachment_previews.remove(index);
                    }
                    self.error = None;
                }
                focus_editor()
            }
            Message::RemoveAttachedPath(index) => {
                if index < self.attached_paths.len() {
                    self.attached_paths.remove(index);
                    self.error = None;
                }
                focus_editor()
            }
            Message::ClearAttachments => {
                self.clear_attachments();
                self.error = None;
                focus_editor()
            }
            Message::Stream(generation, event) => self.handle_stream_event(generation, event),
            Message::VoiceReplyFinished { generation, result } => {
                self.voice_reply_finished(generation, result)
            }
            Message::StopVoicePlayback => {
                self.cancel_voice_reply();
                Task::none()
            }
            Message::TransportError(generation, error) => {
                let reduction = self
                    .stream
                    .transport_failed(generation, error.clone(), &mut self.sessions);
                if matches!(&reduction, StreamReduction::Failed { .. })
                    && self.voice_reply_generation == Some(generation)
                {
                    self.cancel_voice_reply();
                }
                match reduction {
                    StreamReduction::Failed { session_index } => {
                        self.bridge.transport_failed(error);
                        self.sessions.invalidate_history(session_index);
                        Task::batch([
                            self.confirm_provisional_session(session_index),
                            self.maybe_fetch_history(session_index),
                            effects::connect_bridge(),
                            self.maybe_scroll_to_bottom(),
                        ])
                    }
                    StreamReduction::Stale | StreamReduction::Applied => Task::none(),
                    StreamReduction::Terminal | StreamReduction::CancelRemote { .. } => {
                        Task::none()
                    }
                }
            }
            Message::StreamEnded(generation) => {
                let error = fl!("bridge-offline");
                let reduction = self
                    .stream
                    .transport_failed(generation, error.clone(), &mut self.sessions);
                if matches!(&reduction, StreamReduction::Failed { .. })
                    && self.voice_reply_generation == Some(generation)
                {
                    self.cancel_voice_reply();
                }
                match reduction {
                    StreamReduction::Failed { session_index } => {
                        self.bridge.transport_failed(error);
                        self.sessions.invalidate_history(session_index);
                        Task::batch([
                            self.confirm_provisional_session(session_index),
                            self.maybe_fetch_history(session_index),
                            effects::connect_bridge(),
                            self.maybe_scroll_to_bottom(),
                        ])
                    }
                    _ => Task::none(),
                }
            }
            Message::CancelFinished {
                generation,
                result,
            } => {
                if self
                    .stream
                    .cancel_finished(generation, result, &mut self.sessions)
                {
                    Task::batch([
                        self.maybe_scroll_to_bottom(),
                        self.flush_pending_followup(),
                    ])
                } else {
                    Task::none()
                }
            }
            Message::EscapePressed => {
                if !self.flags.overlay {
                    if self.spaces.dialog_open() {
                        return self.update_workspaces(workspaces::Message::Dismiss);
                    }
                    return Task::none();
                }
                if self.live_voice.is_active() {
                    if !self.live_input.is_empty() {
                        self.live_input.clear();
                        return Task::none();
                    }
                    if self.stream.is_active() || self.voice_reply_generation.is_some() {
                        self.cancel_voice_reply();
                        let stop = if self.stream.is_active() {
                            self.stop_stream()
                        } else {
                            Task::none()
                        };
                        let _ = self.live_voice.interrupt_to_listen();
                        return stop;
                    }
                }
                self.cancel_voice_reply();
                let action = if self.voice.is_active() {
                    self.cancel_voice()
                } else if self.stream.is_active() {
                    self.stop_stream()
                } else {
                    Task::none()
                };
                Task::batch([action, self.close_overlay()])
            }
            Message::FocusSessionSearch => {
                self.sidebar_open = true;
                self.sessions_open = true;
                self.session_search_open = true;
                operation::focus(SESSION_SEARCH_ID.clone())
            }
            Message::LinkClicked(uri) => {
                if let Err(error) = open_uri(&uri) {
                    warn!("failed to open link {uri}: {error}");
                }
                Task::none()
            }
            Message::ToggleMic => {
                if self.voice.is_recording() {
                    self.stop_voice()
                } else if self.voice.is_processing() {
                    Task::none()
                } else if self.flags.overlay {
                    Task::batch([self.open_voice_overlay(), self.start_voice_with_mode(VoiceMode::Draft)])
                } else {
                    self.start_voice_with_mode(VoiceMode::Draft)
                }
            }
            Message::ToggleLiveVoice => self.toggle_live_voice(),
            Message::LiveVoiceInputChanged(value) => {
                self.live_input = value;
                Task::none()
            }
            Message::LiveVoiceSubmit => self.submit_live_voice_text(),
            Message::ToggleLiveVoiceSheet => {
                self.live_sheet_expanded = !self.live_sheet_expanded;
                let expanded = self.live_sheet_visible();
                self.overlay.sync_live_voice_surface(expanded)
            }
            Message::LiveVoiceTick => self.live_voice_tick(),
            Message::LiveVoicePartial {
                generation,
                text,
                sample_count,
            } => {
                self.live_voice.apply_partial(generation, text, sample_count);
                let early = self.open_heard_app();
                if self.flags.overlay && self.live_voice.is_active() {
                    Task::batch([early, operation::snap_to_end(VOICE_SCROLL_ID.clone())])
                } else {
                    early
                }
            }
            Message::LiveVoiceSaid { text, accepted } => {
                if accepted {
                    let session = self.stream.session_index().unwrap_or(self.sessions.active_index());
                    self.sessions.add_said(session, text);
                    self.maybe_scroll_to_bottom()
                } else {
                    self.submit_voice_prompt(text)
                }
            }
            Message::LiveVoiceOpened(name) => {
                self.opening_heard_app = false;
                if self.live_voice.is_listening() || self.live_voice.is_transcribing() {
                    self.heard_app = name;
                }
                Task::none()
            }
            Message::LiveVoiceAsked { prompt, app } => {
                let Some(app) = app else {
                    return self.submit_voice_prompt(prompt);
                };
                self.cancel_voice_reply();
                self.error = None;
                self.add_context(format!("The user said \"{prompt}\", and \"{app}\" was opened."));
                Task::none()
            }
            Message::LiveVoiceTranscribed { generation, result } => {
                self.handle_live_voice_transcribed(generation, result)
            }
            Message::StartVoicePtt => {
                if self.flags.overlay && overlay::is_ptt_released() {
                    self.close_overlay()
                } else if self.voice.is_active() {
                    Task::none()
                } else {
                    if self.live_voice.is_active() {
                        self.last_live_stopped_by_ptt = Some(std::time::Instant::now());
                    }
                    self.live_voice.stop();
                    let keep_temp = (self.overlay.is_voice_hud() || self.stream.is_active())
                        && self.sessions.is_active_temporary();
                    let cancel_prev = self.detach_active_voice_stream();
                    if !keep_temp {
                        self.sessions.discard_temporary();
                    }
                    self.error = None;
                    self.voice_hud.clear();
                    self.text_selection.clear();
                    if self.flags.overlay {
                        let surface = if self.overlay.refresh_panel_anchor() {
                            self.overlay.close_surface()
                        } else {
                            self.open_voice_overlay()
                        };
                        Task::batch([
                            cancel_prev,
                            surface,
                            self.start_voice_with_mode(VoiceMode::Agent),
                        ])
                    } else {
                        Task::batch([cancel_prev, self.start_voice_with_mode(VoiceMode::Agent)])
                    }
                }
            }
            Message::StartVoicePttTemporary => {
                if self.flags.overlay && overlay::is_ptt_released() {
                    self.close_overlay()
                } else if self.voice.is_active() {
                    Task::none()
                } else {
                    if self.live_voice.is_active() {
                        self.last_live_stopped_by_ptt = Some(std::time::Instant::now());
                    }
                    self.live_voice.stop();
                    let cancel_prev = self.detach_active_voice_stream();
                    if !self.sessions.is_active_temporary() {
                        self.sessions.new_temporary_session();
                    }
                    self.error = None;
                    self.voice_hud.clear();
                    self.text_selection.clear();
                    if self.flags.overlay {
                        let surface = if self.overlay.refresh_panel_anchor() {
                            self.overlay.close_surface()
                        } else {
                            self.open_voice_overlay()
                        };
                        Task::batch([
                            cancel_prev,
                            surface,
                            self.start_voice_with_mode(VoiceMode::Agent),
                        ])
                    } else {
                        Task::batch([cancel_prev, self.start_voice_with_mode(VoiceMode::Agent)])
                    }
                }
            }
            Message::StartDictation => {
                if self.voice.is_active() {
                    return Task::none();
                }
                let start = self.start_voice_with_mode(VoiceMode::Dictation);
                if let Some(error) = self.error.take() {
                    warn!("cursor dictation failed to start: {error}");
                    return Task::batch([self.close_overlay(), start]);
                }
                Task::batch([self.overlay.open_kind(OverlayKind::Dictation), start])
            }
            Message::DictationInserted { result, .. } => {
                if let Err(error) = result {
                    warn!("cursor dictation failed: {error}");
                }
                self.error = None;
                self.close_overlay()
            }
            Message::CancelVoice => {
                let cancel = self.cancel_voice();
                if self.flags.overlay {
                    Task::batch([cancel, self.close_overlay()])
                } else {
                    cancel
                }
            }
            Message::VoiceTick => self.voice_tick(),
            Message::VoiceHudTick => self.voice_hud_tick(),
            Message::LiveStagePointer(position) => {
                self.overlay.stage_pointer(position);
                Task::none()
            }
            Message::LiveStagePress => self.overlay.stage_press(),
            Message::LiveStageRelease => {
                let (clicked, task) = self.overlay.stage_release();
                if clicked {
                    Task::batch([task, self.toggle_live_voice()])
                } else {
                    task
                }
            }
            Message::LiveStageLeft => {
                self.overlay.stage_left();
                Task::none()
            }
            Message::OverlaySized(id, size) => self.overlay.stage_sized(id, size),
            Message::VoiceHudHover(hovered) => {
                self.voice_hud.hovered = hovered;
                if hovered && self.voice_hud.finished_at.is_some() {
                    self.voice_hud.finished_at = Some(std::time::Instant::now());
                }
                Task::none()
            }
            Message::VoiceHudResizeStart { width, height } => {
                self.voice_hud.resizing = true;
                self.voice_hud.finished_at = None;
                self.voice_hud.pre_resize_size = Some(self.overlay.hud_size());
                let clamped = self.overlay.clamp_hud_size(width, height);
                self.overlay.set_hud_size(clamped);
                self.text_selection.clear();
                self.overlay.begin_voice_resize()
            }
            Message::VoiceHudResizeUpdate { width, height } => {
                let clamped = self.overlay.clamp_hud_size(width, height);
                self.overlay.set_hud_size(clamped);
                Task::none()
            }
            Message::VoiceHudResizeEnd { width, height, changed } => {
                self.voice_hud.resizing = false;
                let prev = self.voice_hud.pre_resize_size.take();
                if !self.stream.is_active() {
                    self.voice_hud.finished_at = Some(std::time::Instant::now());
                }
                if changed {
                    self.voice_hud.pinned_height = true;
                    let clamped = self.overlay.clamp_hud_size(width, height);
                    self.overlay.commit_voice_resize(clamped)
                } else {
                    if let Some(prev) = prev {
                        self.overlay.set_hud_size(prev);
                    }
                    self.overlay.restore_voice_surface()
                }
            }
            Message::VoiceHudResizeReset => {
                self.voice_hud.resizing = false;
                self.voice_hud.pinned_height = false;
                self.voice_hud.pre_resize_size = None;
                if !self.stream.is_active() {
                    self.voice_hud.finished_at = Some(std::time::Instant::now());
                }
                self.overlay.commit_voice_resize(overlay::VoiceHudSize::default())
            }
            Message::AdjustVoiceHudFontSize(delta) => {
                self.overlay.adjust_hud_font_size(delta);
                if self.voice_hud.finished_at.is_some() {
                    self.voice_hud.finished_at = Some(std::time::Instant::now());
                }
                Task::none()
            }
            Message::DismissVoiceHud => {
                self.cancel_voice_reply();
                let cancel_voice = if self.voice.is_active() {
                    self.cancel_voice()
                } else {
                    Task::none()
                };
                let cancel_stream = self.detach_active_voice_stream();
                Task::batch([cancel_voice, cancel_stream, self.close_overlay()])
            }
            Message::CopyVoiceReply => {
                let content = self.text_selection.collect_text().or_else(|| {
                    let full = self.voice_hud_reply().0;
                    (!full.is_empty()).then(|| full.to_string())
                });
                if let Some(content) = content {
                    self.voice_hud.copied_at = Some(std::time::Instant::now());
                    if self.voice_hud.finished_at.is_some() {
                        self.voice_hud.finished_at = Some(std::time::Instant::now());
                    }
                    write_clipboard(content)
                } else {
                    Task::none()
                }
            }
            Message::OpenVoiceInApp => {
                self.cancel_voice_reply();
                let session_id = self.voice_hud_session_id();
                let cancel_voice = if self.voice.is_active() {
                    self.cancel_voice()
                } else {
                    Task::none()
                };
                if self.stream.is_active() || self.stream.is_cancelling() {
                    self.stream.detach(&mut self.sessions);
                    self.overlay.consume_stream_context();
                }
                open_session_in_app(session_id.as_deref());
                Task::batch([cancel_voice, self.close_overlay()])
            }
            Message::AppControl(AppCommand::OpenSession(session_id)) => {
                if self.flags.overlay {
                    return Task::none();
                }
                if let Some(id) = session_id {
                    self.activities.hide();
                    self.memory.hide();
                    self.spaces.hide();
                    self.page = Page::Chat;
                    self.session_menu = None;
                    self.open_remote_session(id)
                } else {
                    Task::none()
                }
            }
            Message::AppControl(AppCommand::OpenAutomations(job_id)) => {
                if self.flags.overlay {
                    return Task::none();
                }
                self.run_quick_action(quick_actions::ActionTarget::Automations { job_id })
            }
            Message::AppControl(AppCommand::ShareToWorkspace(paths)) => {
                if self.flags.overlay {
                    return Task::none();
                }
                self.spaces.offer_share(paths);
                self.run_quick_action(quick_actions::ActionTarget::Workspaces)
            }
            Message::AppControl(AppCommand::OpenView(view)) => {
                if self.flags.overlay {
                    return Task::none();
                }
                let target = match view.as_str() {
                    "memory" => quick_actions::ActionTarget::Memory,
                    "workspaces" => quick_actions::ActionTarget::Workspaces,
                    "activities" => quick_actions::ActionTarget::Activities,
                    "inbox" => quick_actions::ActionTarget::Inbox,
                    _ => return Task::none(),
                };
                self.run_quick_action(target)
            }
            Message::VoicePartial {
                generation,
                text,
                sample_count,
            } => {
                let Some(stop_requested) = self.voice.apply_partial(generation, text, sample_count)
                else {
                    return Task::none();
                };
                let mut tasks = Vec::new();
                if self.voice.auto_send() && !self.voice.partial_text().trim().is_empty() {
                    self.input = text_editor::Content::with_text(self.voice.partial_text());
                    if self.flags.overlay && !self.overlay.is_visible() {
                        tasks.push(self.open_voice_overlay());
                    }
                }
                if stop_requested {
                    tasks.push(self.stop_voice());
                }
                Task::batch(tasks)
            }
            Message::VoiceFinished { generation, result } => {
                let Some((mode, held_ms, partial_text)) = self.voice.finish_meta(generation)
                else {
                    return Task::none();
                };
                let result = match result {
                    Ok((text, placeholder, fresh_endpoint)) => {
                        self.bridge.connected(fresh_endpoint);
                        Ok((text, placeholder))
                    }
                    Err(error) => Err(error),
                };
                if mode == VoiceMode::Dictation {
                    return self.finish_dictation(result, held_ms);
                }
                let auto_send = mode == VoiceMode::Agent;
                let stay_in_hud = auto_send && self.flags.overlay;
                match result {
                    Ok((_text, placeholder)) if placeholder => {
                        self.error = Some(fl!("voice-placeholder"));
                        if stay_in_hud {
                            self.voice_hud.finished_at = Some(std::time::Instant::now());
                            self.open_voice_overlay()
                        } else if self.flags.overlay {
                            self.close_overlay()
                        } else {
                            focus_editor()
                        }
                    }
                    Ok((text, _)) => {
                        let final_text = if !text.trim().is_empty() {
                            text.trim().to_string()
                        } else {
                            partial_text.trim().to_string()
                        };
                        if final_text.is_empty() {
                            if self.flags.overlay {
                                self.close_overlay()
                            } else {
                                self.error = Some(fl!("voice-empty"));
                                focus_editor()
                            }
                        } else if auto_send {
                            self.error = None;
                            if !self.sessions.history_ready()
                                || self
                                    .active_session()
                                    .is_some_and(|s| s.provisional_remote_id.is_some())
                            {
                                self.sessions.new_session();
                            }
                            let min_idx = self.active_session().map_or(0, |s| s.messages.len());
                            self.text_selection.clear();
                            self.voice_hud.begin_prompt(final_text.clone(), min_idx);
                            self.input = text_editor::Content::with_text(&final_text);
                            let submit = self.submit(true);
                            if stay_in_hud {
                                Task::batch([self.open_voice_overlay(), submit])
                            } else {
                                submit
                            }
                        } else {
                            let existing = self.input.text();
                            self.input = text_editor::Content::with_text(
                                &if existing.trim().is_empty() {
                                    final_text
                                } else {
                                    format!("{existing} {final_text}")
                                },
                            );
                            if self.flags.overlay {
                                self.close_overlay()
                            } else {
                                focus_editor()
                            }
                        }
                    }
                    Err(error) => {
                        if auto_send && !partial_text.trim().is_empty() {
                            let text = partial_text.trim().to_string();
                            self.error = None;
                            if !self.sessions.history_ready() {
                                self.sessions.new_session();
                            }
                            let min_idx = self.active_session().map_or(0, |s| s.messages.len());
                            self.text_selection.clear();
                            self.voice_hud.begin_prompt(text.clone(), min_idx);
                            self.input = text_editor::Content::with_text(&text);
                            let submit = self.submit(true);
                            if stay_in_hud {
                                Task::batch([self.open_voice_overlay(), submit])
                            } else {
                                submit
                            }
                        } else if stay_in_hud && held_ms < 500 {
                            self.close_overlay()
                        } else {
                            self.error = Some(error);
                            if stay_in_hud {
                                self.voice_hud.finished_at = Some(std::time::Instant::now());
                                self.open_voice_overlay()
                            } else if self.flags.overlay {
                                self.close_overlay()
                            } else {
                                focus_editor()
                            }
                        }
                    }
                }
            }
            Message::OverlayControl(command) => {
                if !self.flags.overlay {
                    return Task::none();
                }
                match command {
                    OverlayCommand::VoiceStart => {
                        if self.voice.is_active() {
                            return Task::none();
                        }
                        if self.live_voice.is_active() {
                            self.last_live_stopped_by_ptt = Some(std::time::Instant::now());
                        }
                        self.live_voice.stop();
                        let keep_temp = (self.overlay.is_voice_hud() || self.stream.is_active())
                            && self.sessions.is_active_temporary();
                        let cancel_prev = self.detach_active_voice_stream();
                        if !keep_temp {
                            self.sessions.discard_temporary();
                        }
                        self.error = None;
                        self.voice_hud.clear();
                        self.text_selection.clear();
                        let surface = if self.overlay.refresh_panel_anchor() {
                            self.overlay.close_surface()
                        } else {
                            self.open_voice_overlay()
                        };
                        Task::batch([
                            cancel_prev,
                            surface,
                            self.start_voice_with_mode(VoiceMode::Agent),
                        ])
                    }
                    OverlayCommand::VoiceStartTemporary => {
                        if self.voice.is_active() {
                            return Task::none();
                        }
                        if self.live_voice.is_active() {
                            self.last_live_stopped_by_ptt = Some(std::time::Instant::now());
                        }
                        self.live_voice.stop();
                        let cancel_prev = self.detach_active_voice_stream();
                        if !self.sessions.is_active_temporary() {
                            self.sessions.new_temporary_session();
                        }
                        self.error = None;
                        self.voice_hud.clear();
                        self.text_selection.clear();
                        let surface = if self.overlay.refresh_panel_anchor() {
                            self.overlay.close_surface()
                        } else {
                            self.open_voice_overlay()
                        };
                        Task::batch([
                            cancel_prev,
                            surface,
                            self.start_voice_with_mode(VoiceMode::Agent),
                        ])
                    }
                    OverlayCommand::VoiceStop => {
                        if self.voice.is_dictation() {
                            return Task::none();
                        }
                        if self.voice.is_recording() {
                            self.stop_voice()
                        } else if !self.voice.is_processing()
                            && self.overlay.is_visible()
                            && !self.stream.is_active()
                            && self.input.text().trim().is_empty()
                            && self.error.is_none()
                        {
                            self.close_overlay()
                        } else {
                            Task::none()
                        }
                    }
                    OverlayCommand::LiveVoiceToggle => {
                        if self.live_voice.is_active() && self.overlay.is_visible() {
                            self.last_live_stopped_by_ptt = None;
                            self.cancel_voice_reply();
                            let cancel_stream = self.detach_active_voice_stream();
                            Task::batch([cancel_stream, self.close_overlay()])
                        } else if self
                            .last_live_stopped_by_ptt
                            .take()
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(750))
                        {
                            // Tap 1 of a double-tap already closed the live voice bar.
                            self.cancel_voice_reply();
                            let cancel_voice = if self.voice.is_active() {
                                self.cancel_voice()
                            } else {
                                Task::none()
                            };
                            Task::batch([cancel_voice, self.close_overlay()])
                        } else {
                            self.start_live_voice()
                        }
                    }
                    OverlayCommand::DictationToggle => {
                        if self.voice.is_dictation() && self.voice.is_recording() {
                            self.stop_voice()
                        } else {
                            Task::done(cosmic::Action::App(Message::StartDictation))
                        }
                    }
                    OverlayCommand::WakeReload => {
                        self.wake.reload();
                        Task::none()
                    }
                }
            }
            Message::SelectSession(index) => {
                if index == self.sessions.active_index() {
                    self.leaving = None;
                    self.activities.hide();
                    self.memory.hide();
                    self.spaces.hide();
                    return Task::batch([self.maybe_fetch_history(index), self.snap_bottom()]);
                }
                let Some(leave) = self.leave_chat(Message::SelectSession(index)) else {
                    return Task::none();
                };
                let Some(index) = self.sessions.discard_temporary_and_remap(index) else {
                    return leave;
                };
                self.sessions.select(index);
                self.clear_attachments();
                Task::batch([leave, self.maybe_fetch_history(index), self.snap_bottom()])
            }
            Message::NewSession => self.new_chat(None),
            Message::SessionFilterChanged(value) => {
                self.session_filter = value;
                let query = self.session_filter.trim().to_string();
                if query.is_empty() {
                    self.session_hits.clear();
                    return Task::none();
                }
                effects::session_search_due_task(query)
            }
            Message::SessionSearchDue(query) => {
                match self.bridge.endpoint().cloned() {
                    Some(endpoint) if query == self.session_filter.trim() => {
                        effects::search_sessions_task(endpoint, query)
                    }
                    _ => Task::none(),
                }
            }
            Message::SessionSearchFetched { query, result } => {
                if query == self.session_filter.trim() {
                    match result {
                        Ok(hits) => self.session_hits = hits,
                        Err(error) => tracing::warn!(%error, "conversation search failed"),
                    }
                }
                Task::none()
            }
            Message::ToggleSearchSort => {
                self.search_newest = !self.search_newest;
                Task::none()
            }
            Message::OpenArchivedSession(summary) => {
                let index = self.sessions.apply_remote_summary(summary, false);
                self.update(Message::SelectSession(index))
            }
            Message::BeginRenameSession(index) => {
                let Some(session) = self
                    .sessions
                    .get(index)
                    .filter(|session| session.manageable)
                else {
                    return Task::none();
                };
                self.rename_session_title = session.display_title();
                self.renaming_session = Some(index);
                self.hovered_session = None;
                Task::none()
            }
            Message::RenameSessionChanged(value) => {
                self.rename_session_title = value;
                Task::none()
            }
            Message::CancelRenameSession => {
                self.renaming_session = None;
                self.rename_session_title.clear();
                Task::none()
            }
            Message::SaveRenamedSession => {
                let Some(index) = self.renaming_session else {
                    return Task::none();
                };
                if let (Some(id), Some(endpoint)) = (
                    self.sessions.get(index).and_then(|session| session.external_id()).map(str::to_owned),
                    self.bridge.endpoint().cloned(),
                ) {
                    let title = self.rename_session_title.trim().to_string();
                    if title.is_empty() {
                        return Task::none();
                    }
                    self.renaming_session = None;
                    return self.update_external_session(endpoint, id, Some(title), None);
                }
                let Some(id) = self
                    .sessions
                    .get(index)
                    .filter(|session| session.manageable)
                    .and_then(|session| session.remote_id.clone())
                else {
                    return Task::none();
                };
                let title = self.rename_session_title.trim().to_string();
                if title.is_empty() {
                    return Task::none();
                }
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    self.error = Some(fl!("bridge-offline"));
                    return Task::none();
                };
                effects::update_session_task(
                    endpoint,
                    id,
                    SessionUpdateRequest {
                        title: Some(title),
                        archived: None,
                    },
                )
            }
            Message::ArchiveSession(index) => {
                if let (Some(session), Some(endpoint)) = (self.sessions.get(index), self.bridge.endpoint().cloned())
                    && let Some(id) = session.external_id().map(str::to_owned)
                {
                    let archived = !session.archived;
                    return self.update_external_session(endpoint, id, None, Some(archived));
                }
                let Some(session) = self
                    .sessions
                    .get(index)
                    .filter(|session| session.manageable)
                else {
                    return Task::none();
                };
                let Some(id) = session.remote_id.clone() else {
                    return Task::none();
                };
                let archived = !session.archived;
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    self.error = Some(fl!("bridge-offline"));
                    return Task::none();
                };
                effects::update_session_task(
                    endpoint,
                    id,
                    SessionUpdateRequest {
                        title: None,
                        archived: Some(archived),
                    },
                )
            }
            Message::ForkSession(index) => {
                let Some(id) = self
                    .sessions
                    .get(index)
                    .filter(|session| session.manageable)
                    .and_then(|session| session.remote_id.clone())
                else {
                    return Task::none();
                };
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    self.error = Some(fl!("bridge-offline"));
                    return Task::none();
                };
                effects::fork_session_task(endpoint, id, 0)
            }
            Message::ForkFrom(index) => {
                let Some((id, endpoint)) = self.idle_conversation() else {
                    return Task::none();
                };
                let dropped = self
                    .active_session()
                    .map_or(0, |session| session::user_turns_from(&session.messages, index + 1));
                effects::fork_session_task(endpoint, id, dropped)
            }
            Message::AskRewind(index) => {
                self.rewind_confirm = index;
                Task::none()
            }
            Message::Rewind(index) => {
                self.rewind_confirm = None;
                let Some((id, endpoint)) = self.idle_conversation() else {
                    return Task::none();
                };
                let Some(session) = self.active_session() else {
                    return Task::none();
                };
                let Some(prompt) = session
                    .messages
                    .get(index)
                    .filter(|message| message.prompt)
                    .map(|message| message.content.clone())
                else {
                    return Task::none();
                };
                let turns = session::user_turns_from(&session.messages, index);
                effects::revert_session_task(endpoint, id, turns, prompt)
            }
            Message::SessionReverted { prompt, result } => match result {
                Ok(summary) => {
                    let index = self.sessions.apply_remote_summary(summary, false);
                    self.sessions.invalidate_history(index);
                    self.error = None;
                    if index == self.sessions.active_index() {
                        self.input = text_editor::Content::with_text(&prompt);
                    }
                    Task::batch([self.maybe_fetch_history(index), focus_editor()])
                }
                Err(error) => {
                    self.error = Some(error);
                    Task::none()
                }
            },
            Message::SessionUpdated(Ok(summary)) => {
                let became_archived = summary.archived;
                let updated_index = self.sessions.apply_remote_summary(summary, false);
                if became_archived
                    && updated_index == self.sessions.active_index()
                    && !self.stream.is_active()
                    && !self.stream.is_cancelling()
                {
                    self.sessions.new_session();
                }
                self.renaming_session = None;
                self.rename_session_title.clear();
                self.error = None;
                Task::none()
            }
            Message::SessionUpdated(Err(error)) => {
                self.error = Some(error);
                Task::none()
            }
            Message::SessionForked(Ok(summary)) => {
                let index = self.sessions.apply_remote_summary(summary, false);
                self.update(Message::SelectSession(index))
            }
            Message::SessionForked(Err(error)) => {
                self.error = Some(error);
                Task::none()
            }
            Message::FollowUpQueued {
                prompt,
                result: Ok(started),
            } => {
                self.queue_pending = false;
                self.in_flight_followup = None;
                self.queue_tail_task_id = Some(started.task_id);
                self.queued_followups = self.queued_followups.saturating_add(1);
                if self.input.text().trim() == prompt {
                    self.input = text_editor::Content::new();
                    self.clear_attachments();
                }
                self.overlay.consume_stream_context();
                self.error = None;
                let flush = self.flush_pending_followup();
                if self.stream.is_active() || self.stream.is_cancelling() {
                    Task::batch([
                        focus_editor(),
                        flush,
                        Task::done(cosmic::Action::App(Message::QueueTick)),
                    ])
                } else {
                    let session_index = self.sessions.active_index();
                    self.sessions.invalidate_history(session_index);
                    Task::batch([self.maybe_fetch_history(session_index), flush, focus_editor()])
                }
            }
            Message::FollowUpQueued {
                prompt,
                result: Err(error),
            } => {
                self.queue_pending = false;
                self.in_flight_followup = None;
                self.error = Some(error);
                if self.input.text().trim().is_empty() {
                    self.input = text_editor::Content::with_text(&prompt);
                }
                focus_editor()
            }
            Message::RetryHistory => {
                if !self.bridge.begin_connect() {
                    Task::none()
                } else {
                    effects::connect_bridge()
                }
            }
            Message::SessionsTick => {
                self.lists_stale = self.renaming_session.is_some() || !self.can_leave_chat();
                if self.lists_stale {
                    return Task::none();
                }
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    return Task::none();
                };
                Task::batch([
                    effects::external_sessions_task(endpoint.clone()),
                    effects::workspace_list_task(endpoint.clone()),
                    effects::fetch_sessions_task(endpoint, false),
                ])
            }
            Message::SessionsFetched(Ok(summaries)) => {
                self.sessions.set_error(None);
                let active_updated = self.sessions.sync_active_remote(summaries);
                if let Some(target_id) =
                    self.pending_open_session.take_if(|id| !external::is_session_id(id))
                {
                    return self.select_and_load_remote_session(target_id, String::new());
                }
                // Debug builds can open a session directly for UI parity screenshots.
                #[cfg(debug_assertions)]
                if let Ok(target) = env::var("YUOS_SHOT_SESSION") {
                    if let Some(index) = self.sessions.iter().position(|s| s.remote_id.as_deref() == Some(target.as_str())) {
                        if self.sessions.active_index() != index {
                            return Task::done(cosmic::Action::App(Message::SelectSession(index)));
                        }
                    }
                }
                if active_updated && !self.stream.is_active() && !self.stream.is_cancelling() {
                    self.maybe_fetch_history(self.sessions.active_index())
                } else {
                    Task::none()
                }
            }
            Message::SessionsFetched(Err(error)) => {
                self.sessions.set_error(Some(error));
                Task::none()
            }
            Message::HistoryFetched { session_id, result } => {
                let is_active_session = self
                    .active_session()
                    .and_then(|session| session.remote_id.as_deref())
                    == Some(session_id.as_str());
                let Some(reattach) = self.sessions.apply_history(&session_id, result) else {
                    if is_active_session {
                        self.queued_followups = 0;
                        self.queue_tail_task_id = None;
                    }
                    let flush = if is_active_session {
                        self.flush_pending_followup()
                    } else {
                        Task::none()
                    };
                    return Task::batch([self.maybe_scroll_to_bottom(), flush]);
                };
                if !is_active_session {
                    self.sessions.keep_running(reattach.session_index);
                    return Task::none();
                }
                let Some(endpoint) = self.bridge.endpoint().cloned() else {
                    self.error = Some(fl!("bridge-offline"));
                    self.sessions.invalidate_history(reattach.session_index);
                    return self.maybe_fetch_history(reattach.session_index);
                };
                let (abort_handle, abort_registration) = AbortHandle::new_pair();
                let generation = self.stream.start(reattach.session_index, abort_handle);
                self.queued_followups = reattach.queued_after;
                self.queue_tail_task_id = Some(reattach.tail_id);
                let flush = self.flush_pending_followup();
                Task::batch([
                    effects::open_task_stream(
                        endpoint,
                        reattach.id,
                        generation,
                        abort_registration,
                    ),
                    flush,
                    self.maybe_scroll_to_bottom(),
                ])
            }
            Message::ProvisionalResolved {
                session_index,
                session_id,
                result,
            } => {
                let resolved = matches!(&result, Ok(true));
                if let Err(error) = &result {
                    tracing::warn!(%error, "failed to verify provisional Agent session");
                }
                self.sessions
                    .reconcile_provisional(session_index, &session_id, &result);
                if resolved
                    && self.sessions.active_index() == session_index
                    && !self.stream.is_active()
                    && !self.stream.is_cancelling()
                    && self.queue_tail_task_id.is_some()
                {
                    self.sessions.invalidate_history(session_index);
                    return self.maybe_fetch_history(session_index);
                }
                let deferred = self.overlay.take_deferred_submit();
                if resolved
                    && let Some(deferred) = deferred
                    && deferred.session_index == session_index
                    && self.sessions.active_index() == session_index
                    && self.input.text().trim() == deferred.prompt
                    && deferred.activation_generation == self.overlay.activation_generation()
                {
                    self.overlay.set_pending_context(deferred.context);
                    return self.submit(deferred.voice_reply);
                }
                Task::none()
            }
            Message::ModelsFetched(Ok(models)) => {
                self.bridge.models_loaded(models);
                Task::none()
            }
            Message::ModelsFetched(Err(error)) => {
                self.bridge.models_failed(error);
                Task::none()
            }
            Message::Reconnect | Message::BridgeTick => {
                if !self.bridge.begin_connect() {
                    Task::none()
                } else {
                    effects::connect_bridge()
                }
            }
            Message::BridgeConnected(Ok(endpoint)) => {
                self.bridge.connected(endpoint.clone());
                let mut tasks = vec![effects::fetch_models_task(endpoint.clone())];
                if self.page == Page::Automations {
                    tasks.push(self.automations.load(Some(endpoint.clone())));
                } else if self.page != Page::Settings {
                    tasks.push(self.pages.load(self.page, Some(endpoint.clone())));
                }
                if self.memory.is_visible() {
                    tasks.push(self.memory.update(memory_center::Message::Refresh, Some(endpoint.clone())));
                }
                if self.spaces.is_visible()
                    && let Some(request) = self.spaces.update(workspaces::Message::Refresh, true)
                {
                    tasks.push(effects::workspace_task(endpoint.clone(), request));
                }
                if self.flags.overlay && self.voice.is_recording() {
                    let ep = endpoint.clone();
                    tasks.push(Task::perform(
                        async move {
                            recorder::warmup(Some(ep)).await;
                        },
                        |_| cosmic::Action::None,
                    ));
                }
                if !self.flags.overlay {
                    tasks.push(effects::external_sessions_task(endpoint.clone()));
                    tasks.push(effects::external_agents_task(endpoint.clone()));
                    tasks.push(effects::workspace_list_task(endpoint.clone()));
                    tasks.push(effects::fetch_sessions_task(endpoint, false));
                    if self.activities.is_visible() {
                        tasks.push(self.update_activities(activities::Message::Refresh));
                    }
                }
                if self
                    .active_session()
                    .is_some_and(|session| matches!(session.history, HistoryState::Failed(_)))
                {
                    tasks.push(self.maybe_fetch_history(self.sessions.active_index()));
                }
                if self.overlay.auto_submit() && (!self.flags.overlay || self.overlay.is_visible())
                {
                    self.overlay.take_auto_submit();
                    tasks.push(Task::done(cosmic::Action::App(Message::Submit)));
                }
                Task::batch(tasks)
            }
            Message::BridgeConnected(Err(error)) => {
                if self.flags.dictation {
                    warn!("dictation bridge connection failed: {error}");
                }
                self.bridge.connection_failed(error);
                Task::none()
            }
            Message::Layer(LayerEvent::Focused, id) => {
                if self.overlay.is_surface(id)
                    && !self.voice.is_dictation()
                    && !self.overlay.is_voice_hud()
                {
                    focus_editor()
                } else {
                    Task::none()
                }
            }
            Message::OutputAvailable(name, output) => {
                self.overlay.set_output_handle(name, output);
                Task::none()
            }
            Message::Layer(LayerEvent::Unfocused, id) => {
                if !self.overlay.is_surface(id)
                    || self.overlay.file_picker_open()
                    || self.voice.is_dictation()
                    || self.overlay.is_voice_hud()
                    || self.voice.is_active()
                    || self.stream.is_active()
                {
                    return Task::none();
                }
                self.close_overlay()
            }
            Message::Layer(LayerEvent::Done, id) => {
                if self.overlay.layer_done_for(id) {
                    self.live_voice.stop();
                    if self.voice.is_active() {
                        return self.cancel_voice();
                    }
                }
                Task::none()
            }
        }
        })();
        self.sync_voice_hold();
        if self.flags.overlay {
            self.sync_panel_voice_state();
        }
        if self.can_leave_chat()
            && let Some(leaving) = self.leaving.take()
        {
            return Task::batch([task, Task::done(cosmic::Action::App(leaving))]);
        }
        task
    }

    fn view(&self) -> Element<'_, Message> {
        if self.flags.overlay {
            container(widget::Space::new()).into()
        } else {
            self.view_standalone()
        }
    }

    fn view_window(&self, id: SurfaceId) -> Element<'_, Message> {
        if self.flags.overlay && self.overlay.is_surface(id) {
            self.view_overlay()
        } else {
            container(widget::Space::new()).into()
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = Vec::new();
        subscriptions.push(event::listen_with(|event, _, _| match event {
            cosmic::iced::Event::PlatformSpecific(PlatformSpecific::Wayland(
                wayland::Event::Output(output_event, output),
            )) => {
                let name = match output_event {
                    wayland::OutputEvent::Created(Some(info))
                    | wayland::OutputEvent::InfoUpdate(info) => info.name,
                    _ => None,
                };
                name.map(|name| Message::OutputAvailable(name, output))
            }
            _ => None,
        }));
        if self.stream.is_active() { subscriptions.push(cosmic::iced::time::every(Duration::from_secs(3)).map(|_|Message::QueueTick)); }
        if !self.flags.overlay
            && let (Some(endpoint), Some(id)) = (
                self.bridge.endpoint().cloned(),
                self.active_session().and_then(|session| session.external_id()),
            )
        {
            subscriptions.push(
                external::subscription(endpoint, id.to_string())
                    .map(|(id, event)| Message::ExternalEvent(id, event)),
            );
        }
        if self.flags.overlay {
            if !self.flags.private_overlay {
                subscriptions.push(
                    overlay::control_subscription(self.flags.dictation)
                        .map(Message::OverlayControl),
                );
            }
            if self.overlay.is_voice_hud() && !self.voice.is_active() && !self.voice.is_dictation()
            {
                let (full_reply, _) = self.voice_hud_reply();
                let needs_typewriter = self.voice_hud.revealed_chars < full_reply.chars().count();
                if needs_typewriter {
                    subscriptions.push(
                        cosmic::iced::time::every(Duration::from_millis(33))
                            .map(|_| Message::VoiceHudTick),
                    );
                } else if self.voice_hud.finished_at.is_some()
                    || self.voice_hud_copied_recently()
                    || (!self.stream.is_active()
                        && (self.voice_hud.prompt.is_some() || self.error.is_some()))
                {
                    subscriptions.push(
                        cosmic::iced::time::every(Duration::from_millis(250))
                            .map(|_| Message::VoiceHudTick),
                    );
                }
            }
            subscriptions.push(event::listen_with(|event, status, _| match event {
                cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key: Key::Named(Named::Escape),
                    ..
                }) => Some(Message::EscapePressed),
                cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key: Key::Character(key),
                    modifiers,
                    ..
                }) if status == event::Status::Ignored
                    && modifiers.command()
                    && !modifiers.alt() =>
                {
                    match key.as_str() {
                        "c" | "C" if !modifiers.shift() => Some(Message::CopySelection),
                        "d" | "D" if !modifiers.shift() => Some(Message::ToggleLiveVoice),
                        "v" | "V" if !modifiers.shift() => Some(Message::PasteFromClipboard),
                        "+" | "=" => Some(Message::AdjustChatFontSize(1.0)),
                        "-" | "_" => Some(Message::AdjustChatFontSize(-1.0)),
                        "0" if !modifiers.shift() => Some(Message::ResetChatFontSize),
                        _ => None,
                    }
                }
                cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonPressed(
                    cosmic::iced::mouse::Button::Left,
                )) if status == event::Status::Ignored => Some(Message::ClearSelection),
                cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonReleased(
                    cosmic::iced::mouse::Button::Left,
                )) => Some(Message::EndSelectionDrag),
                cosmic::iced::Event::PlatformSpecific(PlatformSpecific::Wayland(
                    wayland::Event::Layer(layer, _, id),
                )) => Some(Message::Layer(layer, id)),
                _ => None,
            }));
            subscriptions.push(event::listen_with(|event, _, id| match event {
                cosmic::iced::Event::Window(
                    cosmic::iced::window::Event::Opened { size, .. }
                    | cosmic::iced::window::Event::Resized(size),
                ) => Some(Message::OverlaySized(id, size)),
                // `mouse_area` loses the cursor before it could report leaving.
                cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::CursorLeft) => {
                    Some(Message::LiveStageLeft)
                }
                _ => None,
            }));
        } else {
            subscriptions.push(event::listen_with(|event, status, _| match event {
                cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key: Key::Named(Named::Escape),
                    ..
                }) => Some(Message::EscapePressed),
                cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key: Key::Character(key),
                    modifiers,
                    ..
                }) if modifiers.command() && !modifiers.alt() => match key.as_str() {
                    "n" if !modifiers.shift() => Some(Message::NewSession),
                    "f" if !modifiers.shift() => Some(Message::FocusSessionSearch),
                    "c" | "C" if !modifiers.shift() && status == event::Status::Ignored => {
                        Some(Message::CopySelection)
                    }
                    "v" | "V" if !modifiers.shift() && status == event::Status::Ignored => {
                        Some(Message::PasteFromClipboard)
                    }
                    "+" | "=" if status == event::Status::Ignored => {
                        Some(Message::AdjustChatFontSize(1.0))
                    }
                    "-" | "_" if status == event::Status::Ignored => {
                        Some(Message::AdjustChatFontSize(-1.0))
                    }
                    "0" if !modifiers.shift() && status == event::Status::Ignored => {
                        Some(Message::ResetChatFontSize)
                    }
                    _ => None,
                },
                cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonPressed(
                    cosmic::iced::mouse::Button::Left,
                )) if status == event::Status::Ignored => Some(Message::ClearSelection),
                cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonReleased(
                    cosmic::iced::mouse::Button::Left,
                )) => Some(Message::EndSelectionDrag),
                cosmic::iced::Event::Window(cosmic::iced::window::Event::FileHovered(_)) => {
                    Some(Message::DragHover(true))
                }
                cosmic::iced::Event::Window(cosmic::iced::window::Event::FilesHoveredLeft) => {
                    Some(Message::DragHover(false))
                }
                cosmic::iced::Event::Window(cosmic::iced::window::Event::FileDropped(paths)) => {
                    Some(Message::PathsDropped(paths))
                }
                _ => None,
            }));
        }
        if self.voice.is_recording() {
            subscriptions.push(
                cosmic::iced::time::every(Duration::from_millis(50)).map(|_| Message::VoiceTick),
            );
        }
        if self.live_voice.needs_tick() {
            subscriptions.push(
                cosmic::iced::time::every(Duration::from_millis(50))
                    .map(|_| Message::LiveVoiceTick),
            );
        }
        // The resident overlay listens for "Hey <name>" whenever the
        // microphone is not already in use for voice input.
        let wake = if self.flags.overlay {
            (!self.flags.dictation && !self.live_voice.needs_tick() && !self.voice.is_active())
                .then(|| self.wake.listen())
                .flatten()
        } else {
            self.wake.enroll()
        };
        if let Some(wake) = wake {
            subscriptions.push(wake.map(Message::Wake));
        }
        if !self.flags.overlay {
            subscriptions.push(overlay::app_control_subscription().map(Message::AppControl));
        }
        if let Some(endpoint) = self.bridge.endpoint().filter(|_| !self.flags.overlay) {
            subscriptions
                .push(external::list_changes(endpoint.clone()).map(|()| Message::SessionsTick));
            if self.lists_stale {
                subscriptions.push(
                    cosmic::iced::time::every(Duration::from_secs(1))
                        .map(|_| Message::SessionsTick),
                );
            }
            if self.activities.should_poll() {
                subscriptions.push(
                    cosmic::iced::time::every(Duration::from_secs(5))
                        .map(|_| Message::Activities(activities::Message::Tick)),
                );
            }
        }
        if self.bridge.endpoint().is_none() && !self.bridge.is_connecting() {
            subscriptions.push(
                cosmic::iced::time::every(Duration::from_secs(3)).map(|_| Message::BridgeTick),
            );
        }
        subscriptions.push(
            cosmic::iced::time::every(Duration::from_secs(2)).map(|_| Message::SystemThemeTick),
        );
        Subscription::batch(subscriptions)
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        let activation = match message.msg {
            Details::Activate => OverlayActivation::default(),
            Details::ActivateAction { action, .. } => {
                OverlayActivation::from_str(&action).unwrap_or_default()
            }
            Details::Open { .. } => return Task::none(),
        };
        self.apply_activation(activation)
    }
}

impl App {
    fn update_activities(&mut self, message: activities::Message) -> Task<Message> {
        if matches!(message, activities::Message::Show) { self.memory.hide();self.spaces.hide(); }
        if self.flags.overlay
            || (matches!(message, activities::Message::Show)
                && self.voice.is_active())
        {
            return Task::none();
        }
        let endpoint = self.bridge.endpoint().cloned();
        match (
            self.activities.update(message, endpoint.is_some()),
            endpoint,
        ) {
            (Some(request), Some(endpoint)) => effects::activity_task(endpoint, request),
            _ => Task::none(),
        }
    }

    fn open_activity_session(&mut self, id: String) -> Task<Message> {
        if self.flags.overlay {
            return Task::none();
        }
        let Some(title) = self.activities.session_title(&id) else {
            return Task::none();
        };
        self.select_and_load_remote_session(id, title)
    }

    fn active_session(&self) -> Option<&LocalSession> {
        self.sessions.active()
    }

    fn open_voice_overlay(&mut self) -> Task<Message> {
        self.voice_prefs = overlay::load_voice_prefs();
        self.overlay.open_kind(OverlayKind::Voice)
    }

    fn close_overlay(&mut self) -> Task<Message> {
        self.live_voice.stop();
        self.live_input.clear();
        self.live_sheet_expanded = false;
        self.cancel_voice_reply();
        self.input = text_editor::Content::new();
        self.voice_hud.clear();
        self.text_selection.clear();
        self.error = None;
        let mut leave = Task::none();
        if self.sessions.is_active_temporary() {
            leave = self.detach_stream();
            self.sessions.discard_temporary();
        } else if self
            .active_session()
            .is_some_and(|session| session.remote_id.is_some() || !session.messages.is_empty())
        {
            self.sessions.new_session();
        }
        self.overlay.report_panel_voice("idle", 0.0);
        Task::batch([leave, self.overlay.close_surface()])
    }

    fn sync_panel_voice_state(&mut self) {
        if !self.flags.overlay || self.voice.is_dictation() {
            return;
        }
        let (phase, peak) = if self.overlay.is_panel_docked() {
            self.voice_phase()
        } else {
            (avatar::Phase::Idle, 0.0)
        };
        self.overlay.report_panel_voice(phase.as_str(), peak);
    }

    /// What the Agent is doing in the current voice conversation, with the input level.
    pub(crate) fn voice_phase(&self) -> (avatar::Phase, f32) {
        use avatar::Phase;
        if let Some(metrics) = self.voice.metrics() {
            (Phase::Listening, metrics.peak)
        } else if self.voice.is_processing() {
            (Phase::Thinking, 0.0)
        } else if self.live_voice.is_listening() {
            (Phase::Listening, self.live_voice.peak())
        } else if self.live_voice.is_transcribing() {
            (Phase::Thinking, 0.0)
        } else if self.live_voice.is_waiting_reply() {
            if self.voice_reply_generation.is_some() {
                (Phase::Speaking, 0.0)
            } else if self.stream.is_active() {
                let (full_reply, _) = self.voice_hud_reply();
                if full_reply.is_empty() {
                    (Phase::Thinking, 0.0)
                } else {
                    (Phase::Speaking, 0.0)
                }
            } else {
                (Phase::Listening, 0.0)
            }
        } else if self.live_voice.is_paused() {
            (Phase::Idle, 0.0)
        } else if self.overlay.is_voice_hud() {
            let (full_reply, _) = self.voice_hud_reply();
            let full_chars = full_reply.chars().count();
            let shown_chars = self.voice_hud.revealed_chars.min(full_chars);
            if self.stream.is_active() {
                if shown_chars == 0 {
                    (Phase::Thinking, 0.0)
                } else {
                    (Phase::Speaking, 0.0)
                }
            } else if shown_chars < full_chars {
                (Phase::Speaking, 0.0)
            } else {
                (Phase::Idle, 0.0)
            }
        } else {
            (Phase::Idle, 0.0)
        }
    }

    pub(crate) fn voice_hud_session_id(&self) -> Option<String> {
        self.active_session().and_then(|s| {
            s.remote_id
                .clone()
                .or_else(|| s.provisional_remote_id.clone())
        })
    }

    pub(crate) fn voice_hud_copied_recently(&self) -> bool {
        self.voice_hud
            .copied_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(1800))
            || self.text_selection.recently_copied()
    }

    fn open_remote_session(&mut self, id: String) -> Task<Message> {
        self.pending_open_session = Some(id.clone());
        if external::is_session_id(&id) {
            return self
                .bridge
                .endpoint()
                .cloned()
                .map_or_else(Task::none, effects::external_sessions_task);
        }
        let found = self
            .sessions
            .iter()
            .position(|session| session.remote_id.as_deref() == Some(&id));
        if found.is_some() {
            self.pending_open_session = None;
            let mut tasks = vec![self.select_and_load_remote_session(id, String::new())];
            if let Some(endpoint) = self.bridge.endpoint().cloned() {
                tasks.push(effects::fetch_sessions_task(endpoint, false));
            }
            return Task::batch(tasks);
        }
        if let Some(endpoint) = self.bridge.endpoint().cloned() {
            effects::fetch_sessions_task(endpoint, false)
        } else {
            Task::none()
        }
    }

    fn select_and_load_remote_session(&mut self, id: String, title: String) -> Task<Message> {
        if !self
            .sessions
            .iter()
            .any(|session| session.remote_id.as_deref() == Some(&id))
        {
            self.sessions.merge_remote(vec![SessionSummary {
                id: id.clone(),
                title,
                last_ts_ms: None,
                message_count: 0,
                manageable: true,
                ..SessionSummary::default()
            }]);
        }
        let Some(index) = self
            .sessions
            .iter()
            .position(|session| session.remote_id.as_deref() == Some(&id))
        else {
            return Task::none();
        };
        if (!self.stream.is_active() || self.stream.session_index() != Some(index))
            && let Some(session) = self.sessions.get_mut(index)
        {
            session.history = HistoryState::NotLoaded;
        }
        self.update(Message::SelectSession(index))
    }

    pub(crate) fn voice_hud_message(&self) -> Option<&session::ChatMessage> {
        if self.voice_hud.prompt.is_none() {
            return None;
        }
        let session = self.active_session()?;
        let slice = session
            .messages
            .get(self.voice_hud.min_message_index..)
            .unwrap_or(&[]);
        slice
            .iter()
            .rev()
            .find(|m| m.role() == session::ChatRole::Assistant)
    }

    pub(crate) fn voice_hud_reply(&self) -> (&str, Option<&str>) {
        let Some(msg) = self.voice_hud_message() else {
            return ("", None);
        };
        (msg.content.trim(), msg.error.as_deref())
    }

    fn run_quick_action(&mut self, target: quick_actions::ActionTarget) -> Task<Message> {
        use quick_actions::ActionTarget;
        match target {
            ActionTarget::Automations { job_id } => {
                if self.flags.overlay {
                    let payload = match job_id.as_deref().filter(|s| !s.is_empty()) {
                        Some(id) => format!("open-automations {id}\n"),
                        None => "open-automations\n".to_string(),
                    };
                    if !overlay::send_app_command(&payload) {
                        match job_id.as_deref().filter(|s| !s.is_empty()) {
                            Some(id) => spawn_detached_overlay(&[
                                "--open-view",
                                &format!("automations:{id}"),
                            ]),
                            None => spawn_detached_overlay(&["--open-view", "automations"]),
                        }
                    }
                    return self.close_overlay();
                }
                self.activities.hide();
                self.memory.hide();
                self.spaces.hide();
                self.session_menu = None;
                self.page = Page::Automations;
                self.automations
                    .focus_job(job_id, self.bridge.endpoint().cloned())
            }
            ActionTarget::Memory => {
                if self.flags.overlay {
                    if !overlay::send_app_command("open-view memory\n") {
                        spawn_detached_overlay(&["--open-view", "memory"]);
                    }
                    return self.close_overlay();
                }
                Task::done(cosmic::Action::App(Message::Memory(
                    memory_center::Message::Show,
                )))
            }
            ActionTarget::Workspaces => {
                if self.flags.overlay {
                    if !overlay::send_app_command("open-view workspaces\n") {
                        spawn_detached_overlay(&["--open-view", "workspaces"]);
                    }
                    return self.close_overlay();
                }
                Task::done(cosmic::Action::App(Message::Workspaces(
                    workspaces::Message::Show,
                )))
            }
            ActionTarget::Activities => {
                if self.flags.overlay {
                    if !overlay::send_app_command("open-view activities\n") {
                        spawn_detached_overlay(&["--open-view", "activities"]);
                    }
                    return self.close_overlay();
                }
                Task::done(cosmic::Action::App(Message::Activities(
                    activities::Message::Show,
                )))
            }
            ActionTarget::Inbox => {
                if self.flags.overlay {
                    if !overlay::send_app_command("open-view inbox\n") {
                        spawn_detached_overlay(&["--open-view", "inbox"]);
                    }
                    return self.close_overlay();
                }
                Task::done(cosmic::Action::App(Message::Navigate(Page::Inbox)))
            }
            external => {
                quick_actions::launch_external(&external);
                if self.flags.overlay {
                    self.close_overlay()
                } else {
                    Task::none()
                }
            }
        }
    }

    fn detach_active_voice_stream(&mut self) -> Task<Message> {
        self.cancel_voice_reply();
        if !self.stream.is_active() && !self.stream.is_cancelling() {
            return Task::none();
        }
        let task_id = self.stream.task_id().map(str::to_string);
        self.stream.detach(&mut self.sessions);
        self.overlay.consume_stream_context();
        if let Some(task_id) = task_id {
            self.cancel_task(task_id, 0)
        } else {
            Task::none()
        }
    }

    fn sync_voice_hud_markdown(&mut self) {
        let (full_reply, _) = self.voice_hud_reply();
        let shown = views::take_chars(full_reply, self.voice_hud.revealed_chars);
        if shown != self.voice_hud.reply_shown {
            let shown = shown.to_string();
            self.voice_hud.reply_markdown = widget::markdown::parse(&shown).collect();
            self.voice_hud.reply_shown = shown;
        }
    }

    fn voice_hud_tick(&mut self) -> Task<Message> {
        if !self.overlay.is_voice_hud() || self.voice.is_active() {
            return Task::none();
        }
        if self
            .voice_hud
            .copied_at
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(1800))
        {
            self.voice_hud.copied_at = None;
        }
        let total_chars = self.voice_hud_reply().0.chars().count();
        if self.voice_hud.revealed_chars < total_chars {
            let remaining = total_chars - self.voice_hud.revealed_chars;
            let step = (remaining / 8).clamp(1, 6);
            self.voice_hud.revealed_chars = (self.voice_hud.revealed_chars + step).min(total_chars);
            self.voice_hud.finished_at = None;
            self.sync_voice_hud_markdown();
            return operation::snap_to_end(VOICE_SCROLL_ID.clone());
        }
        self.sync_voice_hud_markdown();
        if self.live_voice.is_active() {
            self.voice_hud.finished_at = None;
            return Task::none();
        }
        if self.stream.is_active() {
            self.voice_hud.finished_at = None;
            return Task::none();
        }
        if self.voice_hud.hovered || self.voice_hud.resizing || self.text_selection.has_selection() {
            self.voice_hud.finished_at = Some(std::time::Instant::now());
            return Task::none();
        }
        let Some(dismiss_secs) = self.voice_prefs.hud_duration_secs else {
            return Task::none();
        };
        let finished_at = *self
            .voice_hud
            .finished_at
            .get_or_insert_with(std::time::Instant::now);
        if finished_at.elapsed() >= Duration::from_secs(dismiss_secs) {
            return self.close_overlay();
        }
        Task::none()
    }

    fn apply_activation(&mut self, activation: OverlayActivation) -> Task<Message> {
        let query = activation.query.clone();
        let voice = activation.voice;
        self.overlay.begin_activation(activation);
        if let Some(query) = query {
            self.input = text_editor::Content::with_text(&query);
        }
        let mut tasks = Vec::new();
        if self.flags.overlay {
            if voice {
                tasks.push(self.open_voice_overlay());
            }
        } else {
            tasks.push(focus_editor());
        }
        if voice && !self.voice.is_active() && !self.stream.is_active() {
            tasks.push(Task::done(cosmic::Action::App(Message::ToggleMic)));
        } else if self.overlay.auto_submit()
            && self.bridge.endpoint().is_some()
            && !voice
            && !self.stream.is_active()
            && !self.stream.is_cancelling()
        {
            self.overlay.take_auto_submit();
            tasks.push(Task::done(cosmic::Action::App(Message::Submit)));
        }
        Task::batch(tasks)
    }

    fn maybe_fetch_history(&mut self, index: usize) -> Task<Message> {
        let endpoint = self.bridge.endpoint().cloned();
        let Some(remote_id) =
            self.sessions
                .begin_history_load(index, endpoint.is_some(), fl!("bridge-offline"))
        else {
            return Task::none();
        };
        let Some(endpoint) = endpoint else {
            return Task::none();
        };
        effects::fetch_history_task(endpoint, remote_id)
    }

    fn confirm_provisional_session(&self, session_index: usize) -> Task<Message> {
        let Some(endpoint) = self.bridge.endpoint().cloned() else {
            return Task::none();
        };
        let Some(session_id) = self
            .sessions
            .get(session_index)
            .and_then(|session| session.provisional_remote_id.clone())
        else {
            return Task::none();
        };
        effects::confirm_provisional_task(endpoint, session_index, session_id)
    }

    fn maybe_scroll_to_bottom(&self) -> Task<Message> {
        if self.flags.overlay && self.live_voice.is_active() {
            operation::snap_to_end(VOICE_SCROLL_ID.clone())
        } else if self.auto_scroll {
            scroll_to_bottom()
        } else {
            Task::none()
        }
    }

    fn set_chat_font_size(&mut self, size: f32) {
        let clamped = size.clamp(MIN_CHAT_FONT_SIZE, MAX_CHAT_FONT_SIZE).round();
        if (self.chat_font_size - clamped).abs() >= 0.5 {
            self.chat_font_size = clamped;
            save_chat_font_size(clamped);
        }
    }

    fn snap_bottom(&mut self) -> Task<Message> {
        self.auto_scroll = true;
        scroll_to_bottom()
    }

    pub(crate) fn local_pending_prompts(&self) -> Vec<String> {
        let mut prompts = Vec::with_capacity(
            usize::from(self.in_flight_followup.is_some()) + self.pending_followups.len(),
        );
        if let Some(p) = &self.in_flight_followup {
            prompts.push(p.clone());
        }
        for (p, _, _) in &self.pending_followups {
            prompts.push(p.clone());
        }
        prompts
    }

    fn try_push_attachment(&mut self, attachment: ChatAttachment) {
        use base64::Engine as _;
        let mut next = self.attachments.clone();
        next.push(attachment.clone());
        match validate_chat_attachments(&next) {
            Ok(()) => {
                let preview = base64::engine::general_purpose::STANDARD
                    .decode(attachment.data.as_bytes())
                    .ok()
                    .map(cosmic::widget::image::Handle::from_bytes);
                self.attachments = next;
                self.attachment_previews.push(preview);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn clear_attachments(&mut self) {
        self.attachments.clear();
        self.attachment_previews.clear();
        self.attached_paths.clear();
    }

    fn take_attachments(&mut self) -> Vec<ChatAttachment> {
        self.attachment_previews.clear();
        std::mem::take(&mut self.attachments)
    }

    fn take_attached_paths(&mut self) -> Vec<dnd::AttachedPath> {
        std::mem::take(&mut self.attached_paths)
    }

    fn restore_attachments(&mut self, attachments: Vec<ChatAttachment>) {
        self.clear_attachments();
        for attachment in attachments {
            self.try_push_attachment(attachment);
        }
    }

    fn queued_prompt(&self, id: &str) -> Option<String> {
        self.queue
            .tasks()
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.prompt.clone())
    }

    fn queued_prompts(&self) -> Vec<String> {
        self.queue.tasks().iter().map(|task| task.prompt.clone()).collect()
    }

    fn follow_up_request(&self, prompt: String, attachments: Vec<ChatAttachment>) -> ChatRequest {
        ChatRequest {
            prompt: Some(prompt),
            attachments,
            model: None,
            context: self
                .overlay
                .pending_context()
                .map(str::trim)
                .filter(|context| !context.is_empty())
                .map(ToOwned::to_owned),
            branch_context: self
                .active_session()
                .and_then(|session| session.persistent_context.clone()),
            ..ChatRequest::default()
        }
    }

    /// Orca's Queue: while a turn runs, chain the draft after the queue tail
    /// instead of steering into the running turn.
    fn queue_submit(&mut self) -> Task<Message> {
        if !self.stream.is_active() {
            return self.submit(false);
        }
        if self.queue_pending {
            return Task::none();
        }
        let Some(predecessor) = self
            .queue_tail_task_id
            .clone()
            .or_else(|| self.stream.task_id().map(str::to_string))
        else {
            return Task::none();
        };
        let Some(endpoint) = self.bridge.endpoint().cloned() else {
            self.error = Some(fl!("bridge-offline"));
            return Task::none();
        };
        let mut prompt = self.input.text().trim().to_string();
        let attached_paths = self.take_attached_paths();
        if !attached_paths.is_empty() {
            prompt = dnd::format_prompt_with_paths(prompt, &attached_paths);
        }
        if prompt.is_empty() && self.attachments.is_empty() {
            return Task::none();
        }
        if prompt.is_empty() {
            prompt = "Please inspect the attached image.".to_string();
        }
        let attachments = self.take_attachments();
        self.input = text_editor::Content::new();
        self.queue_pending = true;
        self.in_flight_followup = Some(prompt.clone());
        let request = self.follow_up_request(prompt.clone(), attachments);
        Task::batch([
            effects::queue_follow_up_task(endpoint, predecessor, request, prompt),
            focus_editor(),
        ])
    }

    /// Re-chain the queue as `prompts` after the running Job: cancel the
    /// queued Jobs tail-first, then queue the new order. `attachments` go with
    /// the first prompt; `stop` then ends the running turn so it runs next.
    fn rebuild_queue(
        &mut self,
        prompts: Vec<String>,
        attachments: Vec<ChatAttachment>,
        stop: bool,
    ) -> Task<Message> {
        if self.queue_pending || self.queue.is_busy() || !self.stream.is_active() {
            return Task::none();
        }
        let (Some(running), Some(endpoint)) = (
            self.stream.task_id().map(str::to_string),
            self.bridge.endpoint().cloned(),
        ) else {
            return Task::none();
        };
        let queued = self.queue.tasks().iter().map(|task| task.id.clone()).collect();
        let mut attachments = Some(attachments);
        let requests = prompts
            .into_iter()
            .map(|prompt| self.follow_up_request(prompt, attachments.take().unwrap_or_default()))
            .collect();
        self.queue_pending = true;
        effects::rebuild_queue_task(endpoint, running, queued, requests, stop)
    }

    /// The active saved conversation, when nothing is running in it.
    pub(crate) fn idle_conversation(&self) -> Option<(String, BridgeEndpoint)> {
        if self.stream.is_active() || self.stream.is_cancelling() || self.queue_pending {
            return None;
        }
        let id = self
            .active_session()
            .filter(|session| session.manageable && !session.temporary)
            .and_then(|session| session.remote_id.clone())?;
        Some((id, self.bridge.endpoint().cloned()?))
    }

    fn update_workspaces(&mut self, message: workspaces::Message) -> Task<Message> {
        use workspaces::{Dialog, Message as Spaces};

        if self.flags.overlay {
            return Task::none();
        }
        if let Spaces::PickTag(folder) = message {
            return self.spaces.pick(folder);
        }
        let focus = if matches!(message, Spaces::Open(_)) {
            self.external_menu = None;
            self.space_menu = None;
            matches!(message, Spaces::Open(Dialog::Create { .. } | Dialog::Rename { .. }))
        } else {
            false
        };
        let home = self.spaces.home().map(|workspace| workspace.id.clone());
        let endpoint = self.bridge.endpoint().cloned();
        let mut tasks = Vec::new();
        if let (Some(request), Some(endpoint)) =
            (self.spaces.update(message, endpoint.is_some()), &endpoint)
        {
            tasks.push(effects::workspace_task(endpoint.clone(), request));
        }
        if focus {
            tasks.push(operation::focus(workspaces::DIALOG_NAME_ID.clone()));
        }
        if self.spaces.is_visible() {
            self.activities.hide();
            self.memory.hide();
            self.page = Page::Chat;
            let opened = self.spaces.home().map(|workspace| workspace.id.clone());
            if opened != home {
                self.expanded_spaces.extend(opened);
            }
        }
        if let (Some(workspace), Some(endpoint)) = (self.spaces.take_archived(), endpoint) {
            for index in 0..self.sessions.iter().count() {
                let Some(session) = self
                    .sessions
                    .get_mut(index)
                    .filter(|session| session.workspace_id.as_ref() == Some(&workspace))
                else {
                    continue;
                };
                match &session.remote_id {
                    Some(id) if !session.archived => tasks.push(effects::update_session_task(
                        endpoint.clone(),
                        id.clone(),
                        SessionUpdateRequest {
                            title: None,
                            archived: Some(true),
                        },
                    )),
                    Some(_) => {}
                    None => session.workspace_id = None,
                }
            }
        }
        Task::batch(tasks)
    }

    /// A chat can be left once its Job exists and no queue change is in flight.
    fn can_leave_chat(&self) -> bool {
        !self.queue_pending
            && (self.stream.session_index().is_none() || self.stream.task_id().is_some())
    }

    /// Stops following the live reply, which goes on in the background. Only a
    /// temporary chat ends with it.
    fn detach_stream(&mut self) -> Task<Message> {
        let task_id = self.stream.task_id().map(str::to_string);
        let Some(index) = self.stream.detach(&mut self.sessions) else {
            return Task::none();
        };
        self.cancel_voice_reply();
        self.overlay.consume_stream_context();
        if !self.sessions.get(index).is_some_and(|session| session.temporary) {
            self.sessions.keep_running(index);
            return Task::none();
        }
        task_id.map_or_else(Task::none, |task_id| self.cancel_task(task_id, 0))
    }

    /// Leaves the open chat for another one. `None` when it cannot be left yet;
    /// `click` is then repeated as soon as it can.
    fn leave_chat(&mut self, click: Message) -> Option<Task<Message>> {
        if !self.can_leave_chat() {
            self.leaving = Some(click);
            return None;
        }
        self.leaving = None;
        let detach = self.detach_stream();
        self.activities.hide();
        self.memory.hide();
        self.spaces.hide();
        self.renaming_session = None;
        self.queued_followups = 0;
        self.queue_tail_task_id = None;
        self.pending_followups.clear();
        self.in_flight_followup = None;
        self.error = None;
        let queue_reset = self.queue.update(queue_panel::Message::Poll(None), None);
        Some(Task::batch([detach, queue_reset]))
    }

    /// Leaves the open chat for an empty one.
    fn begin_chat(&mut self, workspace: Option<String>, click: Message) -> Option<Task<Message>> {
        self.agent_picker_open = false;
        let leave = self.leave_chat(click)?;
        self.sessions.discard_temporary();
        self.sessions.new_session();
        if let Some(session) = self.sessions.active_mut() {
            session.workspace_id = workspace;
        }
        Some(leave)
    }

    fn new_chat(&mut self, workspace: Option<String>) -> Task<Message> {
        let click = workspace.clone().map_or(Message::NewSession, Message::NewChatIn);
        let Some(leave) = self.begin_chat(workspace, click) else {
            return Task::none();
        };
        self.input = text_editor::Content::new();
        self.clear_attachments();
        Task::batch([leave, focus_editor(), self.snap_bottom()])
    }

    fn submit(&mut self, voice_reply: bool) -> Task<Message> {
        if let Some(workspace) = self.spaces.home().map(|workspace| workspace.id.clone()) {
            if self.input.text().trim().is_empty()
                && self.attachments.is_empty()
                && self.attached_paths.is_empty()
            {
                return Task::none();
            }
            let Some(leave) = self.begin_chat(Some(workspace), Message::Submit) else {
                return Task::none();
            };
            return Task::batch([leave, self.submit(voice_reply)]);
        }
        if self
            .active_session()
            .is_some_and(|session| session.external.is_some())
        {
            return self.submit_external();
        }
        // The Quick panel opens an empty chat while an earlier reply goes on.
        if self.can_leave_chat()
            && self.stream.session_index().is_some_and(|index| index != self.sessions.active_index())
        {
            return Task::batch([self.detach_stream(), self.submit(voice_reply)]);
        }
        let mut prompt = self.input.text().trim().to_string();
        if prompt.is_empty() && self.attachments.is_empty() && self.attached_paths.is_empty() {
            return Task::none();
        }

        let attached_paths = self.take_attached_paths();
        if !attached_paths.is_empty() {
            prompt = dnd::format_prompt_with_paths(prompt, &attached_paths);
        } else if prompt.is_empty() {
            prompt = "Please inspect the attached image.".to_string();
        }
        if self.stream.is_active() || self.stream.is_cancelling() || self.queue_pending {
            let attachments = self.take_attachments();
            self.input = text_editor::Content::new();
            self.error = None;
            self.pending_followups.push_back((prompt, attachments, voice_reply));
            return Task::batch([self.flush_pending_followup(), focus_editor()]);
        }
        if self
            .active_session()
            .is_some_and(|session| session.provisional_remote_id.is_some())
        {
            let active = self.sessions.active_index();
            self.overlay.defer_submit(active, prompt, voice_reply);
            return self.confirm_provisional_session(active);
        }
        if !self.sessions.history_ready() {
            return self.maybe_fetch_history(self.sessions.active_index());
        }
        let attachments = self.take_attachments();
        self.input = text_editor::Content::new();
        self.start_new_stream(prompt, attachments, voice_reply)
    }

    fn submit_external(&mut self) -> Task<Message> {
        let mut prompt = self.input.text().trim().to_string();
        let attached_paths = self.take_attached_paths();
        if !attached_paths.is_empty() {
            prompt = dnd::format_prompt_with_paths(prompt, &attached_paths);
        }
        if prompt.is_empty() && self.attachments.is_empty() {
            return Task::none();
        }
        let Some(endpoint) = self.bridge.endpoint().cloned() else {
            self.error = Some(fl!("bridge-offline"));
            return Task::none();
        };
        let Some(id) = self.active_session().and_then(|session| session.external_id()).map(str::to_owned) else {
            return Task::none();
        };
        let attachments = self.take_attachments();
        self.input = text_editor::Content::new();
        self.error = None;
        Task::perform(
            external::prompt(endpoint, id, prompt, attachments),
            |result| cosmic::Action::App(Message::ExternalActionDone(result.map_err(|error| format!("{error:#}")))),
        )
    }

    fn update_external_session(
        &self,
        endpoint: BridgeEndpoint,
        id: String,
        title: Option<String>,
        archived: Option<bool>,
    ) -> Task<Message> {
        Task::perform(
            async move {
                external::update_session(endpoint.clone(), id, title, archived).await?;
                external::list_sessions(endpoint).await
            },
            |result| cosmic::Action::App(Message::ExternalSessionsFetched(result.map_err(|error| format!("{error:#}")), None)),
        )
    }

    /// POST/DELETE a sub-path of the active external session.
    fn external_action(
        &mut self,
        method: reqwest::Method,
        action: String,
        body: Option<serde_json::Value>,
    ) -> Task<Message> {
        let (Some(endpoint), Some(id)) = (
            self.bridge.endpoint().cloned(),
            self.active_session().and_then(|session| session.external_id()).map(str::to_owned),
        ) else {
            return Task::none();
        };
        Task::perform(external::act(endpoint, method, id, action, body), |result| {
            cosmic::Action::App(Message::ExternalActionDone(result.map_err(|error| format!("{error:#}"))))
        })
    }

    fn start_new_stream(
        &mut self,
        prompt: String,
        attachments: Vec<ChatAttachment>,
        voice_reply: bool,
    ) -> Task<Message> {
        self.start_stream(prompt, attachments, voice_reply, false)
    }

    fn start_stream(
        &mut self,
        prompt: String,
        attachments: Vec<ChatAttachment>,
        voice_reply: bool,
        interrupt_active: bool,
    ) -> Task<Message> {
        self.cancel_voice_reply();
        if self.live_voice.is_active() {
            self.live_voice.enter_waiting_reply();
        }
        let cancel_voice = if self.voice.is_active() {
            self.cancel_voice()
        } else {
            Task::none()
        };
        let Some(endpoint) = self.bridge.endpoint().cloned() else {
            self.error = Some(fl!("bridge-offline"));
            self.input = text_editor::Content::with_text(&prompt);
            self.restore_attachments(attachments);
            if self.bridge.begin_connect() {
                return Task::batch([cancel_voice, effects::connect_bridge()]);
            }
            return cancel_voice;
        };

        self.error = None;
        self.queued_followups = 0;
        self.queue_tail_task_id = None;
        let spoken_reply = self.sessions.pending_spoken_reply();
        let stream_session = self.sessions.begin_stream(prompt.clone());
        let one_shot_context = self
            .overlay
            .pending_context()
            .map(str::trim)
            .filter(|context| !context.is_empty())
            .map(ToOwned::to_owned);
        self.overlay
            .begin_stream_context(one_shot_context.is_some());
        let request = ChatRequest {
            prompt: Some(prompt),
            attachments,
            session_id: stream_session.remote_id,
            workspace_id: if stream_session.temporary {
                None
            } else {
                self.active_session()
                    .and_then(|session| session.workspace_id.clone())
            },
            model: None,
            context: one_shot_context,
            branch_context: stream_session.persistent_context,
            spoken_reply,
            // Live Voice is a conversation: an answer soon is worth more than much thought.
            reasoning_effort: (voice_reply && self.live_voice.is_active())
                .then(|| "quick".to_string()),
            interrupt_active,
            temporary: stream_session.temporary,
            ..ChatRequest::default()
        };
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        let queue_reset = self.queue.update(queue_panel::Message::Poll(None), None);
        let generation = self.stream.start(stream_session.index, abort_handle);
        let voice_reply_enabled = voice_reply && overlay::load_voice_prefs().voice_reply;
        self.voice_reply_generation = voice_reply_enabled.then_some(generation);
        self.voice_reply_text.reset();
        self.voice_reply_sender = None;
        self.voice_reply_emitted = false;
        self.voice_reply_task_id = None;
        self.voice_reply_spoken = Default::default();
        let stream_task = effects::open_stream(endpoint, request, generation, abort_registration);
        Task::batch([cancel_voice, stream_task, queue_reset, self.snap_bottom()])
    }

    fn flush_pending_followup(&mut self) -> Task<Message> {
        if self.pending_followups.is_empty() {
            return Task::none();
        }
        if self.stream.is_active() || self.stream.is_cancelling() {
            let has_session_id = self.active_session().is_some_and(|session| {
                session.remote_id.is_some() || session.provisional_remote_id.is_some()
            });
            if !has_session_id || self.queue_pending {
                // Wait ~20ms for TaskStarted so the steering turn lands in the same session.
                return Task::none();
            }
            if self.stream.is_active() && self.queue.count() > 0 {
                // An interrupt cancels every active Job in the conversation, so
                // steer by putting the message first in the queue and stopping
                // only the running turn.
                let Some((prompt, attachments, _)) = self.pending_followups.pop_front() else {
                    return Task::none();
                };
                let mut prompts = self.queued_prompts();
                prompts.insert(0, prompt);
                return self.rebuild_queue(prompts, attachments, true);
            }
            let Some((prompt, attachments, voice_reply)) = self.pending_followups.pop_front() else {
                return Task::none();
            };
            self.queue_pending = false;
            self.in_flight_followup = None;
            self.queued_followups = 0;
            self.queue_tail_task_id = None;
            self.stream.detach(&mut self.sessions);
            self.overlay.consume_stream_context();
            return self.start_stream(prompt, attachments, voice_reply, true);
        }
        if let Some((prompt, attachments, voice_reply)) = self.pending_followups.pop_front() {
            return self.start_stream(prompt, attachments, voice_reply, false);
        }
        Task::none()
    }

    fn queue_voice_delta(&mut self, generation: u64, delta: &str) -> Task<Message> {
        if self.voice_reply_generation != Some(generation) {
            return Task::none();
        }
        let sentences = self.voice_reply_text.push(delta);
        Task::batch(
            sentences
                .into_iter()
                .map(|sentence| self.queue_voice_sentence(generation, sentence)),
        )
    }

    fn queue_voice_sentence(&mut self, generation: u64, sentence: String) -> Task<Message> {
        if sentence.trim().is_empty() {
            return Task::none();
        }
        self.voice_reply_emitted = true;
        if let Some(sender) = &self.voice_reply_sender {
            let _ = sender.send(sentence);
            return Task::none();
        }
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let _ = sender.send(sentence);
        self.voice_reply_sender = Some(sender);
        let (abort, registration) = AbortHandle::new_pair();
        self.voice_playback_abort = Some(abort);
        effects::speak_voice_reply(
            receiver,
            generation,
            self.voice_reply_spoken.clone(),
            self.voice_hold.subscribe(),
            registration,
        )
    }

    fn finish_voice_reply(&mut self, generation: u64, fallback: Option<String>) -> Task<Message> {
        if self.voice_reply_generation != Some(generation) {
            return Task::none();
        }
        let mut task = Task::none();
        if let Some(sentence) = self.voice_reply_text.flush() {
            task = self.queue_voice_sentence(generation, sentence);
        }
        if !self.voice_reply_emitted
            && let Some(answer) = fallback
        {
            task = self.queue_voice_sentence(generation, answer);
        }
        if self.voice_reply_sender.take().is_none() {
            self.voice_reply_task_id = None;
            self.cancel_voice_reply();
        }
        task
    }

    fn voice_reply_finished(&mut self, generation: u64, result: Result<(), String>) -> Task<Message> {
        if self.voice_reply_generation != Some(generation) {
            return Task::none();
        }
        if let Err(error) = result {
            warn!("voice reply playback failed: {error}");
        } else {
            self.voice_reply_task_id = None;
        }
        self.voice_playback_abort = None;
        self.cancel_voice_reply();
        Task::none()
    }

    fn cancel_voice_reply(&mut self) {
        if let Some(abort) = self.voice_playback_abort.take() {
            abort.abort();
        }
        if let Some(task_id) = self.voice_reply_task_id.take() {
            let spoken = self
                .voice_reply_spoken
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .join(" ");
            self.sessions.mark_spoken(&task_id, spoken);
        }
        self.voice_reply_generation = None;
        self.voice_reply_text.reset();
        self.voice_reply_sender = None;
        self.voice_reply_emitted = false;
    }

    fn handle_stream_event(&mut self, generation: u64, event: StreamEvent) -> Task<Message> {
        let task_started = matches!(event, StreamEvent::TaskStarted(_));
        let stream_done = matches!(event, StreamEvent::Done(_));
        let voice_delta = if self.voice_reply_generation == Some(generation) {
            match &event {
                StreamEvent::Delta(delta) => Some(delta.text.clone()),
                _ => None,
            }
        } else {
            None
        };
        let stream_session_index = self.stream.session_index();
        let reduction = self.stream.reduce(generation, event, &mut self.sessions);
        let speech_task = match &reduction {
            StreamReduction::Applied if let Some(delta) = voice_delta.as_deref() => {
                self.queue_voice_delta(generation, delta)
            }
            StreamReduction::Terminal
                if stream_done && self.voice_reply_generation == Some(generation) =>
            {
                let answer = stream_session_index
                    .and_then(|index| self.sessions.get(index))
                    .and_then(|session| session.messages.last())
                    .filter(|message| message.role() == session::ChatRole::Assistant)
                    .map(|message| message.content.clone());
                self.finish_voice_reply(generation, answer)
            }
            StreamReduction::Failed { .. } | StreamReduction::Terminal
                if self.voice_reply_generation == Some(generation) =>
            {
                self.cancel_voice_reply();
                Task::none()
            }
            _ => Task::none(),
        };
        if task_started && !matches!(reduction, StreamReduction::Stale) {
            if self.voice_reply_generation == Some(generation) {
                self.voice_reply_task_id = self.stream.task_id().map(str::to_string);
            }
            if self.queue_tail_task_id.is_none() {
                self.queue_tail_task_id = self.stream.task_id().map(str::to_string);
            }
            self.overlay.consume_stream_context();
        }
        let ui_task = match reduction {
            StreamReduction::CancelRemote { task_id } => self.cancel_task(task_id, generation),
            StreamReduction::Failed { session_index } => {
                play_system_sound("error", "0.80");
                let mut tasks = vec![
                    self.confirm_provisional_session(session_index),
                    self.maybe_scroll_to_bottom(),
                ];
                if self.queued_followups > 0 {
                    self.sessions.invalidate_history(session_index);
                    tasks.push(self.maybe_fetch_history(session_index));
                } else {
                    self.queue_tail_task_id = None;
                    tasks.push(self.flush_pending_followup());
                }
                Task::batch(tasks)
            }
            StreamReduction::Terminal => {
                if stream_done && self.voice_reply_generation != Some(generation) {
                    play_system_sound("agent", "0.80");
                };
                let confirm = stream_session_index
                    .map(|index| self.confirm_provisional_session(index))
                    .unwrap_or_else(Task::none);
                if (self.queued_followups > 0 || self.queue_pending)
                    && let Some(session_index) = stream_session_index
                {
                    self.sessions.invalidate_history(session_index);
                    Task::batch([
                        confirm,
                        self.maybe_fetch_history(session_index),
                        self.maybe_scroll_to_bottom(),
                    ])
                } else if !self.pending_followups.is_empty() {
                    self.queue_tail_task_id = None;
                    Task::batch([
                        confirm,
                        self.flush_pending_followup(),
                        self.maybe_scroll_to_bottom(),
                    ])
                } else if self.overlay.auto_submit()
                    && (!self.flags.overlay || self.overlay.is_visible())
                {
                    self.queue_tail_task_id = None;
                    self.overlay.take_auto_submit();
                    Task::batch([
                        confirm,
                        Task::done(cosmic::Action::App(Message::Submit)),
                        self.maybe_scroll_to_bottom(),
                    ])
                } else {
                    self.queue_tail_task_id = None;
                    Task::batch([confirm, self.maybe_scroll_to_bottom()])
                }
            }
            StreamReduction::Applied if task_started => Task::batch([
                self.maybe_scroll_to_bottom(),
                self.flush_pending_followup(),
                self.say_to_task(),
                Task::done(cosmic::Action::App(Message::QueueTick)),
            ]),
            StreamReduction::Applied => self.maybe_scroll_to_bottom(),
            StreamReduction::Stale => Task::none(),
        };
        Task::batch([speech_task, ui_task])
    }

    fn active_history_ready(&self) -> bool {
        self.sessions.history_ready()
    }

    fn stop_stream(&mut self) -> Task<Message> {
        self.cancel_voice_reply();
        self.unsaid.clear();
        let Some(request) = self.stream.request_cancel() else {
            return Task::none();
        };
        self.overlay.consume_stream_context();
        match request {
            CancelRequest::AwaitTask => self.maybe_scroll_to_bottom(),
            CancelRequest::Remote { task_id, generation } => Task::batch([
                self.cancel_task(task_id, generation),
                self.maybe_scroll_to_bottom(),
            ]),
        }
    }

    fn cancel_task(&self, task_id: String, generation: u64) -> Task<Message> {
        let Some(endpoint) = self.bridge.endpoint().cloned() else {
            return Task::none();
        };
        effects::cancel_stream(endpoint, task_id, generation)
    }

    fn start_voice_with_mode(&mut self, mode: VoiceMode) -> Task<Message> {
        if self.voice.is_active()
            || (mode == VoiceMode::Draft && (self.stream.is_active() || self.stream.is_cancelling()))
        {
            return Task::none();
        }
        match self.voice.start_with_mode(mode) {
            Ok(()) => {
                self.error = None;
                let endpoint = self.bridge.endpoint().cloned();
                return Task::perform(
                    async move { recorder::warmup(endpoint).await },
                    |fresh| match fresh {
                        Some(ep) => cosmic::Action::App(Message::BridgeConnected(Ok(ep))),
                        None => cosmic::Action::None,
                    },
                );
            }
            Err(error) => {
                warn!("voice recording unavailable: {error}");
                self.error = Some(format!("{}: {error}", fl!("voice-unavailable")));
            }
        }
        Task::none()
    }

    fn stop_voice(&mut self) -> Task<Message> {
        match self.voice.stop(self.bridge.endpoint().cloned()) {
            Ok(task) => task,
            Err(error) => {
                self.error = Some(error);
                Task::none()
            }
        }
    }

    fn cancel_voice(&mut self) -> Task<Message> {
        self.voice.cancel()
    }

    fn voice_tick(&mut self) -> Task<Message> {
        match self.voice.tick() {
            VoiceTick::Continue => {
                if self.voice.auto_send() && overlay::is_ptt_released() {
                    return self.stop_voice();
                }
                self.voice.poll_partial(self.bridge.endpoint().cloned())
            }
            VoiceTick::Stop => self.stop_voice(),
            VoiceTick::Failed(error) => {
                if self.flags.dictation || self.voice.is_dictation() {
                    warn!("cursor dictation recording failed: {error}");
                    self.error = None;
                    self.close_overlay()
                } else {
                    self.error = Some(error);
                    if self.flags.overlay {
                        self.voice_hud.finished_at = Some(std::time::Instant::now());
                        self.open_voice_overlay()
                    } else {
                        Task::none()
                    }
                }
            }
        }
    }

    fn finish_dictation(
        &mut self,
        result: Result<(String, bool), String>,
        held_ms: u64,
    ) -> Task<Message> {
        match result {
            Ok((_, true)) => {
                warn!("cursor dictation returned placeholder transcript");
            }
            Ok((text, false)) if !text.trim().is_empty() => {
                let text = text.trim().to_string();
                self.error = None;
                return Task::batch([
                    self.close_overlay(),
                    Task::perform(dictation::insert(text.clone()), move |result| {
                        cosmic::Action::App(Message::DictationInserted {
                            text: text.clone(),
                            result: result.map_err(|error| error.to_string()),
                        })
                    }),
                ]);
            }
            Ok(_) => {
                if held_ms >= 500 {
                    warn!("cursor dictation produced empty transcript");
                }
            }
            Err(error) => {
                if held_ms >= 500 {
                    warn!("dictation transcription failed: {error}");
                }
            }
        }
        self.error = None;
        self.close_overlay()
    }

    pub(crate) fn has_live_sheet_content(&self) -> bool {
        self.error.is_some()
            || self.active_session().is_some_and(|s| {
                s.messages
                    .iter()
                    .any(|m| !m.is_visibly_empty() || m.in_progress || m.error.is_some())
            })
    }

    pub(crate) fn live_sheet_visible(&self) -> bool {
        self.live_sheet_expanded && self.has_live_sheet_content()
    }

    fn start_live_voice(&mut self) -> Task<Message> {
        self.voice_prefs = overlay::load_voice_prefs();
        let cancel_ptt = if self.voice.is_active() {
            self.cancel_voice()
        } else {
            Task::none()
        };
        self.error = None;
        self.voice_hud.finished_at = None;
        self.live_input.clear();
        let has_content = self.has_live_sheet_content();
        self.live_sheet_expanded = has_content;
        if let Err(error) = self.live_voice.start() {
            self.error = Some(error);
            self.live_sheet_expanded = true;
            return if self.flags.overlay {
                Task::batch([cancel_ptt, self.overlay.open_live_voice(true)])
            } else {
                cancel_ptt
            };
        }
        if self.stream.is_active() || self.voice_reply_generation.is_some() {
            self.live_voice.enter_waiting_reply();
        }
        let mut tasks = vec![cancel_ptt];
        if self.flags.overlay {
            let expanded = self.live_sheet_visible();
            tasks.push(self.overlay.open_live_voice(expanded));
            if expanded {
                tasks.push(operation::snap_to_end(VOICE_SCROLL_ID.clone()));
            }
        }
        let endpoint = self.bridge.endpoint().cloned();
        tasks.push(Task::perform(
            async move {
                recorder::warmup(endpoint).await;
            },
            |_| cosmic::Action::None,
        ));
        Task::batch(tasks)
    }

    fn submit_live_voice_text(&mut self) -> Task<Message> {
        let prompt = self.live_input.trim().to_string();
        if prompt.is_empty() {
            return Task::none();
        }
        self.live_input.clear();
        self.error = None;
        self.live_sheet_expanded = true;
        if !self.sessions.history_ready()
            || self
                .active_session()
                .is_some_and(|s| s.provisional_remote_id.is_some())
        {
            self.sessions.new_session();
        }
        let min_idx = self.active_session().map_or(0, |s| s.messages.len());
        self.text_selection.clear();
        self.voice_hud.begin_prompt(prompt.clone(), min_idx);
        self.input = text_editor::Content::with_text(&prompt);
        let submit = self.submit(false);
        if self.flags.overlay {
            Task::batch([
                self.overlay.open_live_voice(true),
                submit,
                operation::snap_to_end(VOICE_SCROLL_ID.clone()),
            ])
        } else {
            Task::batch([submit, self.maybe_scroll_to_bottom()])
        }
    }

    fn toggle_live_voice(&mut self) -> Task<Message> {
        if self.live_voice.is_waiting_reply() {
            // Clicking Stop/Mic while AI is streaming/speaking interrupts AI and listens immediately.
            self.cancel_voice_reply();
            let stop_stream = if self.stream.is_active() {
                self.stop_stream()
            } else {
                Task::none()
            };
            if let Err(error) = self.live_voice.interrupt_to_listen() {
                self.error = Some(error);
            }
            return stop_stream;
        }
        if self.live_voice.is_listening() || self.live_voice.is_transcribing() {
            if self.flags.overlay {
                // Keep the persistent Skydive pill open for typing, release the microphone.
                self.live_voice.pause();
                return operation::focus(LIVE_INPUT_ID.clone());
            } else {
                self.live_voice.stop();
            }
            return Task::none();
        }
        self.start_live_voice()
    }

    fn open_heard_app(&mut self) -> Task<Message> {
        let speech = self.live_voice.preview_text();
        if self.opening_heard_app
            || self.heard_app.is_some()
            || self.live_reply_running()
            || !self.live_voice.is_listening()
            || !live_voice::may_open(speech)
        {
            return Task::none();
        }
        self.opening_heard_app = true;
        effects::open_heard_app(speech.to_owned())
    }

    fn live_reply_running(&self) -> bool {
        self.stream.is_active()
            || self.stream.is_cancelling()
            || self.voice_reply_generation.is_some()
    }

    /// The spoken reply waits while the user speaks. The task itself goes on.
    fn sync_voice_hold(&self) {
        let held = self.live_reply_running()
            && (self.live_voice.is_listening() || self.live_voice.is_transcribing());
        self.voice_hold.send_if_modified(|current| std::mem::replace(current, held) != held);
    }

    /// Hands the running task what the user said; it waits here until the task has an ID.
    fn say_to_task(&mut self) -> Task<Message> {
        let (Some(endpoint), Some(task_id)) = (self.bridge.endpoint().cloned(), self.stream.task_id())
        else {
            return Task::none();
        };
        if self.unsaid.is_empty() {
            return Task::none();
        }
        let text = std::mem::take(&mut self.unsaid).join("\n");
        effects::say_to_task(endpoint, task_id.to_owned(), text)
    }

    fn live_voice_tick(&mut self) -> Task<Message> {
        if self.live_reply_running() {
            self.live_replied_at = Some(std::time::Instant::now());
        }
        let ai_busy = self.live_reply_running();
        match self
            .live_voice
            .tick(self.bridge.endpoint().cloned(), ai_busy)
        {
            LiveVoiceTick::Continue => Task::none(),
            LiveVoiceTick::Transcribe(task) | LiveVoiceTick::Partial(task) => task,
            LiveVoiceTick::AutoPaused => Task::none(),
            LiveVoiceTick::Failed(error) => {
                self.error = Some(error);
                if self.flags.overlay {
                    self.live_sheet_expanded = true;
                    self.overlay.sync_live_voice_surface(true)
                } else {
                    Task::none()
                }
            }
        }
    }

    fn handle_live_voice_transcribed(
        &mut self,
        generation: u64,
        result: Result<(String, bool, BridgeEndpoint), String>,
    ) -> Task<Message> {
        let transcript = match result {
            Ok((text, false, fresh_ep)) => {
                self.bridge.connected(fresh_ep);
                Some(text)
            }
            Ok((_, true, fresh_ep)) => {
                self.bridge.connected(fresh_ep);
                self.error = Some(fl!("voice-placeholder"));
                None
            }
            Err(error) => {
                if !error.is_empty() {
                    warn!("live voice transcription failed: {error}");
                    self.error = Some(error);
                }
                None
            }
        };
        let opened = self.heard_app.take();
        let reply = if self.voice_hud_reply().0.ends_with(['?', '？']) {
            live_voice::Reply::Asked
        } else if self.live_reply_running() {
            live_voice::Reply::Working
        } else {
            live_voice::Reply::Done
        };
        let Some(prompt) = self
            .live_voice
            .finish_transcription(generation, transcript, reply)
        else {
            if self.flags.overlay && self.error.is_some() {
                self.live_sheet_expanded = true;
                return self.overlay.sync_live_voice_surface(true);
            }
            return Task::none();
        };
        if live_voice::is_clear(&prompt) && overlay::clear_canvas() {
            return Task::none();
        }
        if self.live_reply_running() && live_voice::is_stop(&prompt) {
            let _ = self.live_voice.interrupt_to_listen();
            return self.stop_stream();
        }
        if self.stream.is_active() {
            self.voice_hud.prompt = Some(prompt.clone());
            self.unsaid.push(prompt);
            return self.say_to_task();
        }
        if let Some(app) = opened {
            self.add_context(format!(
                "\"{app}\" is already open: it was opened while the user was still speaking."
            ));
        } else if live_voice::may_open(&prompt) {
            return effects::open_asked_app(prompt);
        }
        self.submit_voice_prompt(prompt)
    }

    /// Tells the Agent with the next message what happened without it.
    fn add_context(&mut self, note: String) {
        let context = match self.overlay.pending_context() {
            Some(context) => format!("{context}\n\n{note}"),
            None => note,
        };
        self.overlay.set_pending_context(Some(context));
    }

    fn submit_voice_prompt(&mut self, prompt: String) -> Task<Message> {
        self.cancel_voice_reply();
        self.error = None;
        self.live_input.clear();
        self.live_sheet_expanded = true;
        if !self.sessions.history_ready()
            || self
                .active_session()
                .is_some_and(|s| s.provisional_remote_id.is_some())
        {
            self.sessions.new_session();
        }
        let min_idx = self.active_session().map_or(0, |s| s.messages.len());
        self.text_selection.clear();
        self.voice_hud.begin_prompt(prompt.clone(), min_idx);
        self.input = text_editor::Content::with_text(&prompt);
        let submit = self.submit(true);
        if self.flags.overlay {
            Task::batch([
                self.overlay.open_live_voice(true),
                submit,
                operation::snap_to_end(VOICE_SCROLL_ID.clone()),
            ])
        } else {
            Task::batch([submit, self.maybe_scroll_to_bottom()])
        }
    }
}

async fn run_wl_paste(args: &[&str]) -> Option<Vec<u8>> {
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::process::Command::new("/usr/bin/wl-paste")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output.status.success().then_some(output.stdout)
}

async fn read_clipboard_paste() -> ClipboardPaste {
    let types_raw = match run_wl_paste(&["--list-types"]).await {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => return ClipboardPaste::Empty,
    };
    let types: Vec<&str> = types_raw
        .lines()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();

    const IMAGE_MIMES: [(&str, &str); 4] = [
        ("image/png", "png"),
        ("image/jpeg", "jpg"),
        ("image/webp", "webp"),
        ("image/gif", "gif"),
    ];
    for &(mime, ext) in &IMAGE_MIMES {
        if types.iter().any(|t| t.eq_ignore_ascii_case(mime)) {
            let Some(bytes) = run_wl_paste(&["--no-newline", "--type", mime]).await else {
                continue;
            };
            let stamp = crate::session::now_ms();
            let name = format!("clipboard-{stamp}.{ext}");
            return match ChatAttachment::from_bytes(name, &bytes) {
                Ok(att) => ClipboardPaste::Image(att),
                Err(err) => ClipboardPaste::Error(err.to_string()),
            };
        }
    }

    if types.iter().any(|t| t.eq_ignore_ascii_case("text/uri-list"))
        && let Some(raw) = run_wl_paste(&["--no-newline", "--type", "text/uri-list"]).await
    {
        let list = String::from_utf8_lossy(&raw);
        let mut paths = Vec::new();
        for line in list.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Ok(url) = url::Url::parse(line)
                && url.scheme() == "file"
                && let Ok(path) = url.to_file_path()
                && path.exists()
            {
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            return ClipboardPaste::Paths(paths);
        }
    }

    let text_bytes = match run_wl_paste(&["--no-newline", "--type", "text/plain;charset=utf-8"]).await
    {
        Some(bytes) => Some(bytes),
        None => run_wl_paste(&["--no-newline"]).await,
    };
    match text_bytes {
        Some(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.is_empty() {
                ClipboardPaste::Empty
            } else {
                ClipboardPaste::Text(text)
            }
        }
        None => ClipboardPaste::Empty,
    }
}

const DEFAULT_CHAT_FONT_SIZE: f32 = 14.0;
const MIN_CHAT_FONT_SIZE: f32 = 11.0;
const MAX_CHAT_FONT_SIZE: f32 = 24.0;

fn ui_prefs_path() -> Option<std::path::PathBuf> {
    env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config/yuos/agent-ui.json"))
}

fn load_chat_font_size() -> f32 {
    let Some(path) = ui_prefs_path() else {
        return DEFAULT_CHAT_FONT_SIZE;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return DEFAULT_CHAT_FONT_SIZE;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return DEFAULT_CHAT_FONT_SIZE;
    };
    val.get("chat_font_size")
        .and_then(|v| v.as_f64())
        .map(|v| (v as f32).clamp(MIN_CHAT_FONT_SIZE, MAX_CHAT_FONT_SIZE).round())
        .unwrap_or(DEFAULT_CHAT_FONT_SIZE)
}

fn save_chat_font_size(size: f32) {
    let Some(path) = ui_prefs_path() else {
        return;
    };
    let mut obj = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    obj.insert(
        "chat_font_size".into(),
        serde_json::Value::from(size.round() as u32),
    );
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string(&serde_json::Value::Object(obj)) {
        let _ = std::fs::write(&path, format!("{serialized}\n"));
    }
}

fn focus_editor() -> Task<Message> {
    operation::focus(EDITOR_ID.clone())
}

fn scroll_to_bottom() -> Task<Message> {
    operation::snap_to_end(CHAT_SCROLL_ID.clone())
}

fn open_uri(uri: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(uri)
        .spawn()
        .map(|_| ())
}

fn write_clipboard(content: String) -> Task<Message> {
    selectable::spawn_wl_copy(content.clone());
    cosmic::iced::clipboard::write(content)
}

fn open_session_in_app(session_id: Option<&str>) {
    if overlay::send_open_in_app(session_id) {
        return;
    }
    match session_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => spawn_detached_overlay(&["--session", id]),
        None => spawn_detached_overlay(&[]),
    }
}

fn parse_arguments() -> (
    yuos_sdk::ask_yu::UiArguments,
    bool,
    bool,
    bool,
    bool,
    Option<String>,
    Option<String>,
) {
    let mut raw_args = env::args().skip(1);
    let mut filtered = Vec::new();
    let mut open_session = None;
    let mut open_view = None;
    while let Some(arg) = raw_args.next() {
        if arg == "--session" {
            if let Some(id) = raw_args.next() {
                if !id.trim().is_empty() {
                    open_session = Some(id);
                }
            }
        } else if let Some(id) = arg.strip_prefix("--session=") {
            if !id.trim().is_empty() {
                open_session = Some(id.to_string());
            }
        } else if arg == "--open-view" {
            if let Some(view) = raw_args.next() {
                if !view.trim().is_empty() {
                    open_view = Some(view);
                }
            }
        } else if let Some(view) = arg.strip_prefix("--open-view=") {
            if !view.trim().is_empty() {
                open_view = Some(view.to_string());
            }
        } else {
            filtered.push(arg);
        }
    }
    let mut parsed = yuos_sdk::ask_yu::parse_ui_arguments(filtered);
    let hidden = parsed
        .unknown
        .iter()
        .any(|argument| argument.as_str() == "--hidden");
    let dictation = parsed.unknown.iter().any(|argument| argument == "--dictation");
    let temp = parsed.unknown.iter().any(|argument| argument == "--temp");
    let live_voice = parsed.unknown.iter().any(|argument| argument == "--live-voice");
    parsed.unknown.retain(|argument| {
        argument != "--hidden"
            && argument != "--dictation"
            && argument != "--temp"
            && argument != "--live-voice"
            && argument != "--open-app"
    });
    if parsed.help {
        eprintln!("{}", yuos_sdk::ask_yu::UI_USAGE);
        eprintln!("yuos-agent-ui --open-app        Focus or launch the Yu Agent app window");
        eprintln!("yuos-agent-ui --session <id>    Open a specific conversation in the Agent app");
        eprintln!("yuos-agent-ui --live-voice      Toggle persistent hands-free voice listening dialog");
        eprintln!("yuos-agent-ui --ptt-start       Start push-to-talk voice overlay");
        eprintln!("yuos-agent-ui --ptt-start-temp  Start temporary push-to-talk voice overlay (no history/memory)");
        eprintln!("yuos-agent-ui --ptt-stop        Stop push-to-talk and send to Yu Agent");
        eprintln!("yuos-agent-ui --dictation-toggle Start cursor dictation, or stop it and type into the focused application");
        std::process::exit(0);
    }
    for argument in &parsed.unknown {
        eprintln!("warning: ignoring unknown flag: {argument}");
    }
    (parsed, hidden, dictation, temp, live_voice, open_session, open_view)
}

/// Deliver a share request to the Agent window, starting it when it is not running.
fn hand_off_workspace_share(paths: &[String]) -> bool {
    let command = workspace_share::command(paths);
    if overlay::send_app_command(&command) {
        return true;
    }
    spawn_detached_overlay(&["--open-view", "workspaces"]);
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if overlay::send_app_command(&command) {
            return true;
        }
    }
    eprintln!("The Agent window did not accept the Workspace share request.");
    false
}

fn spawn_detached_overlay(args: &[&str]) {
    if let Ok(exe) = env::current_exe() {
        let _ = std::process::Command::new(exe)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

fn handle_fast_control_cli() -> bool {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--live-voice") => {
            if !overlay::send_live_voice_toggle() {
                spawn_detached_overlay(&["--overlay", "--live-voice"]);
            }
            true
        }
        Some("--ptt-start") => {
            if !overlay::send_ptt_start() {
                spawn_detached_overlay(&["--overlay", "--voice"]);
            }
            true
        }
        Some("--ptt-start-temp") => {
            if !overlay::send_ptt_start_temp() {
                spawn_detached_overlay(&["--overlay", "--voice", "--temp"]);
            }
            true
        }
        Some("--ptt-stop") => {
            overlay::send_ptt_stop();
            true
        }
        Some("--dictation-toggle") => {
            if !overlay::send_dictation_toggle() {
                spawn_detached_overlay(&["--overlay", "--dictation"]);
            }
            true
        }
        Some("--open-app") => overlay::send_open_in_app(None),
        Some("--open-view") => args
            .get(1)
            .is_some_and(|view| overlay::send_app_command(&format!("open-view {view}\n"))),
        Some("--session") => {
            let id = args.get(1).map(String::as_str);
            overlay::send_open_in_app(id)
        }
        Some(arg) if arg.starts_with("--session=") => {
            let id = arg.strip_prefix("--session=").filter(|s| !s.is_empty());
            overlay::send_open_in_app(id)
        }
        _ => false,
    }
}

fn flags_from_arguments(parsed: yuos_sdk::ask_yu::UiArguments) -> Flags {
    let activation = match parsed.activation_from_process_socket() {
        Ok(activation) => activation,
        Err(error) => {
            eprintln!("failed to read Ask Yu activation: {error}");
            std::process::exit(2);
        }
    };
    let voice = activation
        .as_ref()
        .map(|activation| activation.voice)
        .unwrap_or(parsed.voice);
    let query = activation
        .as_ref()
        .and_then(|activation| activation.query.clone())
        .or(parsed.query);
    let context = activation
        .as_ref()
        .and_then(|activation| activation.context.clone())
        .or(parsed.context);
    Flags {
        overlay: parsed.overlay,
        private_overlay: false,
        hidden: false,
        dictation: false,
        open_session: None,
        open_view: None,
        voice,
        live_voice: false,
        temp: false,
        query,
        context,
        activation,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UiLaunchMode {
    Window,
    SharedOverlay,
    PrivateOverlay,
}

impl UiLaunchMode {
    fn from_arguments(arguments: &yuos_sdk::ask_yu::UiArguments) -> Self {
        if !arguments.overlay {
            Self::Window
        } else if arguments.context_socket
            || arguments.context.is_some()
            || arguments.query.is_some()
        {
            Self::PrivateOverlay
        } else {
            Self::SharedOverlay
        }
    }

    fn exits_on_close(self) -> bool {
        self == Self::PrivateOverlay
    }
}

fn overlay_settings(exit_on_close: bool) -> Settings {
    Settings::default()
        .no_main_window(true)
        .exit_on_close(exit_on_close)
        .size_limits(
            Limits::NONE
                .min_width(1.0)
                .min_height(120.0)
                .max_width(960.0)
                .max_height(960.0),
        )
}

fn detect_agent_config_mtime() -> (Option<std::time::SystemTime>, Option<std::time::SystemTime>) {
    let user = env::var_os("HOME")
        .map(|home| std::path::PathBuf::from(home).join(".config/yuos/config.json"))
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok());
    let system = std::fs::metadata("/etc/yuos/config.json")
        .ok()
        .and_then(|meta| meta.modified().ok());
    (user, system)
}

fn detect_system_dark_mode() -> Option<bool> {
    if let Some(home) = env::var_os("HOME").map(std::path::PathBuf::from) {
        let quiet_path = home.join(".local/share/yuos/apps/desktop-shell/quiet-desktop.json");
        if let Ok(raw) = std::fs::read_to_string(&quiet_path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        {
            if let Some(app) = val.get("appearance").and_then(|v| v.as_str()) {
                match app.trim().to_ascii_lowercase().as_str() {
                    "light" => return Some(false),
                    "dark" => return Some(true),
                    _ => {}
                }
            }
            if let Some(preset) = val.get("themePreset").and_then(|v| v.as_str()) {
                match preset.trim().to_ascii_lowercase().as_str() {
                    "paper" | "light" => return Some(false),
                    "midnight" | "dark" => return Some(true),
                    _ => {}
                }
            }
        }
        let cosmic_path = home.join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
        if let Ok(raw) = std::fs::read_to_string(&cosmic_path) {
            match raw.trim() {
                "false" => return Some(false),
                "true" => return Some(true),
                _ => {}
            }
        }
    }
    None
}

fn query_accounts_property(uid: u32, property: &str) -> Option<String> {
    let object_path = format!("/org/freedesktop/Accounts/User{uid}");
    let output = std::process::Command::new("busctl")
        .args([
            "--system",
            "--timeout=2s",
            "get-property",
            "org.freedesktop.Accounts",
            &object_path,
            "org.freedesktop.Accounts.User",
            property,
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8(output.stdout).ok()?;
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("s ")?.trim();
    let unquoted = rest.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(unquoted.len());
    let mut chars = unquoted.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    let out = out.trim().to_string();
    (!out.is_empty()).then_some(out)
}

fn resolve_user_profile() -> (
    String,
    Option<(std::path::PathBuf, Option<std::time::SystemTime>)>,
) {
    let mut username = env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();

    let mut display_name = String::new();
    let current_uid = std::fs::metadata("/proc/self")
        .ok()
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m));

    if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let fields: Vec<&str> = line.split(':').collect();
            if fields.len() >= 6 {
                let name = fields[0].trim();
                let uid_ok = current_uid.is_some() && fields[2].parse::<u32>().ok() == current_uid;
                if uid_ok || (!username.is_empty() && name == username) {
                    if username.is_empty() {
                        username = name.to_string();
                    }
                    let gecos = fields[4].split(',').next().unwrap_or("").trim();
                    if !gecos.is_empty() {
                        display_name = gecos.to_string();
                    }
                    break;
                }
            }
        }
    }

    let mut icon_from_accounts: Option<std::path::PathBuf> = None;
    if let Some(uid) = current_uid {
        if let Some(real_name) = query_accounts_property(uid, "RealName") {
            display_name = real_name;
        }
        if let Some(icon_file) = query_accounts_property(uid, "IconFile") {
            icon_from_accounts = Some(std::path::PathBuf::from(icon_file));
        }
    }

    let final_name = if !display_name.is_empty() {
        display_name
    } else if !username.is_empty() {
        username.clone()
    } else {
        fl!("user")
    };

    let home = env::var_os("HOME").map(std::path::PathBuf::from);
    let mut candidates = Vec::new();
    if let Some(icon) = icon_from_accounts {
        candidates.push(icon);
    }
    if let Some(home) = &home {
        candidates.push(home.join(".face"));
        candidates.push(home.join(".face.icon"));
        candidates.push(home.join(".config/yuos/avatar.png"));
        candidates.push(home.join(".config/yuos/avatar.jpg"));
    }
    if !username.is_empty() {
        candidates.push(std::path::Path::new("/var/lib/AccountsService/icons").join(&username));
    }

    let avatar_info = candidates.into_iter().find_map(|p| {
        let meta = std::fs::metadata(&p).ok()?;
        (meta.is_file() && meta.len() > 0).then(|| (p, meta.modified().ok()))
    });

    (final_name, avatar_info)
}

fn main() -> cosmic::iced::Result {
    if handle_fast_control_cli() {
        return Ok(());
    }
    let (parsed, hidden, dictation, temp, live_voice, open_session, open_view) = parse_arguments();
    if parsed.overlay && hidden && overlay::is_daemon_running(dictation) {
        return Ok(());
    }
    if !["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
    {
        eprintln!("Yu Agent UI requires a graphical Wayland or X11 session.");
        std::process::exit(1);
    }
    let launch_mode = UiLaunchMode::from_arguments(&parsed);
    let mut flags = flags_from_arguments(parsed);
    match flags
        .context
        .as_deref()
        .map_or(workspace_share::Request::NotShare, workspace_share::from_context)
    {
        workspace_share::Request::NotShare => {}
        workspace_share::Request::Paths(paths) => {
            std::process::exit(if hand_off_workspace_share(&paths) { 0 } else { 1 });
        }
        workspace_share::Request::Invalid => {
            eprintln!("Ignored a Workspace share request without usable absolute paths.");
            std::process::exit(2);
        }
    }
    let use_layer_overlay = flags.overlay && (hidden || dictation || flags.voice || live_voice);
    flags.overlay = use_layer_overlay;
    flags.private_overlay = use_layer_overlay && launch_mode == UiLaunchMode::PrivateOverlay;
    flags.hidden = hidden;
    flags.dictation = dictation;
    flags.temp = temp;
    flags.live_voice = live_voice;
    flags.open_session = open_session;
    flags.open_view = open_view;
    let mut settings = if use_layer_overlay {
        overlay_settings(launch_mode.exits_on_close())
    } else {
        Settings::default().size_limits(Limits::NONE.min_width(640.0).min_height(420.0))
    };
    if let Some(is_dark) = detect_system_dark_mode() {
        settings = settings.theme(if is_dark {
            cosmic::Theme::dark()
        } else {
            cosmic::Theme::light()
        });
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .try_init();
    localize::localize();
    cosmic::app::run::<App>(settings, flags)
}

fn play_system_sound(name: &str, volume: &str) {
    let path = format!("/usr/share/yuos/sounds/{name}.wav");
    if !std::path::Path::new(&path).is_file() {
        return;
    }
    let _ = std::process::Command::new("/usr/bin/pw-play")
        .args(["--media-role", "Notification", "--volume", volume, &path])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/main.rs"));
}
