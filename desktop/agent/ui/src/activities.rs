//! Fetched Activity views and unsaved forms. The broker, not this reducer,
//! owns Activity lifecycle and durable work; leaving this view cancels nothing.

mod capability_policy;
mod continuity;
mod execution_limits;
mod monetary_budget;
mod object_state;
mod progress;
mod scheduling_priority;
mod automatic_work;

pub use capability_policy::Message as CapabilityPolicyMessage;
pub use continuity::Message as ContinuityMessage;
pub use execution_limits::Message as ExecutionLimitsMessage;
pub use monetary_budget::Message as MonetaryBudgetMessage;
pub use object_state::Message as ObjectStateMessage;
pub use scheduling_priority::Message as SchedulingPriorityMessage;
pub use automatic_work::Message as AutomaticWorkMessage;

use yuos_agent_protocol::{
    ActivityAttentionDecision, ActivityAttentionIssue, ActivityAttentionNotification,
    ActivityDecisionStatus, ActivityJobView, ActivityObjectStatus, ActivityReceiptOutcome,
    ActivityReceiptReport, ActivityReceiptSource, ActivityReceiptView, ActivityResource,
    AppDeclaredEffect, AppEffectKind, AppEffectRecovery, AppEffectTargetKind, AppEffectTargetState,
    AppObjectDescription, ReceiptDeclaredEffect, ReceiptResultKind,
};
use cosmic::iced::{Alignment, Length, widget::text::LineHeight};
use cosmic::widget::{Column, Row, button, container, scrollable, text};
use cosmic::iced::{Background, Border};
use cosmic::{Element, theme, widget};

use crate::bridge::{
    ActivityCapabilityPolicy, ActivityCapabilityPolicyEnabledRequest,
    ActivityCapabilityPolicyResponse, ActivityCapabilityPolicySetRequest, ActivityCreateRequest,
    ActivityDetailResponse, ActivityExecutionLimits, ActivityExecutionLimitsEnabledRequest,
    ActivityExecutionLimitsResponse, ActivityExecutionLimitsSetRequest, ActivityListResponse,
    ActivityMonetaryBudget, ActivityMonetaryBudgetEnabledRequest, ActivityMonetaryBudgetResponse,
    ActivityMonetaryBudgetSetRequest, ActivityObjectAttachRequest, ActivityObjectStateQuery,
    ActivityObjectStateRecordRequest, ActivityObjectStateResponse, ActivityObjectsResponse,
    ActivityOperationPreview, ActivityOperationPreviewRequest, ActivityReceiptsResponse,
    ActivityRunRequest, ActivitySchedulingPolicy, ActivitySchedulingPriority,
    ActivitySchedulingPriorityResponse, ActivitySchedulingPrioritySetRequest, ActivityState,
    ActivityTransitionRequest, ActivityUpdateRequest, ActivityView, ActivityWorkResponse,
    CancelResponse, ObjectStateEntry,
};
use crate::{Message as AppMessage, fl, icons, styles};
use crate::pages::sm_button;
use crate::styles::Btn;
use crate::views::{colored, medium, muted, semibold};

#[derive(Debug, Clone, Copy)]
pub enum Field {
    Title,
    Goal,
    Criteria,
    Boundaries,
    CompletionNote,
    Prompt,
}

#[derive(Debug, Clone, Copy)]
pub enum ObjectField {
    Label,
    AppId,
    ObjectType,
    ObjectId,
    Revision,
}

#[derive(Debug, Clone)]
pub enum Message {
    Show,
    Back,
    Refresh,
    RefreshReceipts,
    DetailTab(DetailTab),
    ToggleRun(String),
    CapabilityPolicy(CapabilityPolicyMessage),
    Continuity(ContinuityMessage),
    ExecutionLimits(ExecutionLimitsMessage),
    MonetaryBudget(MonetaryBudgetMessage),
    SchedulingPriority(SchedulingPriorityMessage),
    AutomaticWork(AutomaticWorkMessage),
    ObjectState(ObjectStateMessage),
    Tick,
    Filter(Option<ActivityState>),
    FilterMenu(bool),
    Open(String),
    New,
    Edit,
    Discard,
    Field(Field, String),
    AddResource,
    ResourceLabel(usize, String),
    ResourceReference(usize, String),
    RemoveResource(usize),
    DescribeObjects,
    PreviewObjectOperation(String),
    NewObject,
    ObjectField(ObjectField, String),
    AttachObject,
    DiscardObject,
    Save,
    Transition(ActivityState),
    UseSession(Option<String>),
    Run,
    CancelJob(String),
    RetryJob(String),
    Loaded {
        generation: u64,
        result: Result<Response, String>,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Progress,
    History,
    Settings,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    List(Option<ActivityState>),
    Get(String),
    Receipts(String),
    ExportContinuity(String),
    ImportContinuity {
        request: yuos_agent_protocol::ActivityContinuityImportRequest,
        document: Box<yuos_agent_protocol::ActivityContinuityDocument>,
    },
    GetCapabilityPolicy(String),
    SetCapabilityPolicy {
        activity_id: String,
        request: ActivityCapabilityPolicySetRequest,
        previous: Option<Box<ActivityCapabilityPolicy>>,
    },
    EnableCapabilityPolicy {
        activity_id: String,
        request: ActivityCapabilityPolicyEnabledRequest,
        previous: Box<ActivityCapabilityPolicy>,
    },
    GetExecutionLimits(String),
    SetExecutionLimits {
        activity_id: String,
        request: ActivityExecutionLimitsSetRequest,
        previous: Option<Box<ActivityExecutionLimits>>,
    },
    EnableExecutionLimits {
        activity_id: String,
        request: ActivityExecutionLimitsEnabledRequest,
        previous: Box<ActivityExecutionLimits>,
    },
    GetMonetaryBudget(String),
    SetMonetaryBudget {
        activity_id: String,
        request: ActivityMonetaryBudgetSetRequest,
        previous: Option<Box<ActivityMonetaryBudget>>,
    },
    EnableMonetaryBudget {
        activity_id: String,
        request: ActivityMonetaryBudgetEnabledRequest,
        previous: Box<ActivityMonetaryBudget>,
    },
    GetSchedulingPriority(String),
    GetAutomaticWork(String),
    SetAutomaticWork {
        activity_id: String,
        request: yuos_agent_protocol::AutoWorkSetRequest,
    },
    EnableAutomaticWork {
        activity_id: String,
        request: yuos_agent_protocol::AutoWorkEnabledRequest,
    },
    SetSchedulingPriority {
        activity_id: String,
        request: ActivitySchedulingPrioritySetRequest,
        previous: Option<Box<ActivitySchedulingPolicy>>,
    },
    ObjectStateList {
        activity_id: String,
        query: ActivityObjectStateQuery,
    },
    RecordObjectState {
        activity_id: String,
        request: ActivityObjectStateRecordRequest,
    },
    Objects(String),
    OperationPreview {
        activity_id: String,
        reference: String,
        request: ActivityOperationPreviewRequest,
    },
    AttachObject(String, ActivityObjectAttachRequest),
    Create(ActivityCreateRequest),
    Update(String, ActivityUpdateRequest),
    Transition(String, ActivityTransitionRequest),
    Run(String, ActivityRunRequest),
    CancelJob(String),
    RetryJob(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Request {
    pub(crate) generation: u64,
    pub(crate) action: Action,
}

#[derive(Debug, Clone)]
pub enum Response {
    List(ActivityListResponse),
    Detail(Box<ActivityDetailResponse>),
    Receipts(ActivityReceiptsResponse),
    ContinuityDocument(Box<yuos_agent_protocol::ActivityContinuityDocument>),
    ContinuityImported(Box<yuos_agent_protocol::ActivityContinuityImportAcknowledgement>),
    CapabilityPolicy(ActivityCapabilityPolicyResponse),
    CapabilityPolicySaved(Box<ActivityCapabilityPolicy>),
    ExecutionLimits(ActivityExecutionLimitsResponse),
    ExecutionLimitsSaved(Box<ActivityExecutionLimits>),
    MonetaryBudget(ActivityMonetaryBudgetResponse),
    MonetaryBudgetSaved(Box<ActivityMonetaryBudget>),
    SchedulingPriority(ActivitySchedulingPriorityResponse),
    SchedulingPrioritySaved(Box<ActivitySchedulingPolicy>),
    AutomaticWork(Box<yuos_agent_protocol::ActivityAutoWorkResponse>),
    AutomaticWorkSaved(Box<yuos_agent_protocol::ActivityAutoWork>),
    ObjectState(ActivityObjectStateResponse),
    ObjectStateRecorded(Box<ObjectStateEntry>),
    Objects(ActivityObjectsResponse),
    OperationPreview(Box<ActivityOperationPreview>),
    Saved(Box<ActivityView>),
    Work(ActivityWorkResponse),
    JobCancellation(CancelResponse),
}

#[derive(Debug, Default)]
pub(crate) struct Activities {
    visible: bool,
    generation: u64,
    pending: Option<Action>,
    list: Vec<ActivityView>,
    filter: Option<ActivityState>,
    filter_open: bool,
    selected: Option<String>,
    detail: Option<ActivityDetailResponse>,
    detail_tab: DetailTab,
    expanded_run: Option<String>,
    receipts: Option<ActivityReceiptsResponse>,
    continuity: continuity::State,
    capability_policy: capability_policy::State,
    execution_limits: execution_limits::State,
    monetary_budget: monetary_budget::State,
    scheduling_priority: scheduling_priority::State,
    automatic_work: automatic_work::State,
    object_state: object_state::State,
    form: Option<ActivityCreateRequest>,
    object_form: Option<ActivityObjectAttachRequest>,
    objects: Option<ActivityObjectsResponse>,
    operation_preview: Option<OperationPreviewView>,
    refresh_objects_after_detail: bool,
    completion_note: String,
    prompt: String,
    continue_session: Option<String>,
    error: Option<String>,
    notice: Option<String>,
}

#[derive(Debug)]
struct OperationPreviewView {
    reference: String,
    request: ActivityOperationPreviewRequest,
    preview: ActivityOperationPreview,
}

impl Activities {
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn should_poll(&self) -> bool {
        self.visible
            && self.pending.is_none()
            && self.form.is_none()
            && !self.continuity.is_editing()
            && self.object_form.is_none()
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none()
            && !self.automatic_work.is_editing()
            && self.prompt.is_empty()
            && self.completion_note.is_empty()
            && self.error.is_none()
    }

    pub(crate) fn hide(&mut self) {
        self.visible = false;
        self.receipts = None;
        self.continuity = continuity::State::default();
        self.execution_limits.response = None;
        self.monetary_budget.response = None;
        self.scheduling_priority.response = None;
        self.automatic_work.response = None;
        self.capability_policy.response = None;
        self.object_state.entries = None;
        self.operation_preview = None;
        if !self.can_edit_forms() {
            self.form = None;
            self.object_form = None;
            self.object_state.form = None;
            self.execution_limits.form = None;
            self.monetary_budget.form = None;
            self.scheduling_priority.form = None;
            self.automatic_work.form = None;
            self.capability_policy.form = None;
        }
        self.invalidate();
    }

    fn can_edit_forms(&self) -> bool {
        self.pending.as_ref().is_none_or(|action| {
            matches!(
                action,
                Action::List(_)
                    | Action::Get(_)
                    | Action::Receipts(_)
                    | Action::ExportContinuity(_)
                    | Action::GetExecutionLimits(_)
                    | Action::GetMonetaryBudget(_)
                    | Action::GetSchedulingPriority(_)
                    | Action::GetAutomaticWork(_)
                    | Action::GetCapabilityPolicy(_)
                    | Action::ObjectStateList { .. }
                    | Action::Objects(_)
                    | Action::OperationPreview { .. }
            )
        })
    }

    pub(crate) fn session_title(&self, id: &str) -> Option<String> {
        self.detail
            .as_ref()
            .filter(|detail| {
                detail.sessions.iter().any(|session| session == id)
                    || detail
                        .jobs
                        .iter()
                        .any(|job| job.session_id.as_deref() == Some(id))
            })
            .map(|detail| detail.activity.title.clone())
    }

    pub(crate) fn object_operation_text(&self, reference: &str) -> Option<String> {
        self.declared_object_description(reference)
            .map(object_operation_text)
    }

    fn declared_object_description(&self, reference: &str) -> Option<&AppObjectDescription> {
        let objects = self.objects.as_ref()?;
        if self.selected.as_deref() != Some(objects.activity_id.as_str()) {
            return None;
        }
        objects
            .objects
            .iter()
            .find(|object| {
                object.reference == reference && object.status == ActivityObjectStatus::Declared
            })?
            .description
            .as_ref()
    }

    fn preview_context_matches(
        &self,
        activity_id: &str,
        reference: &str,
        request: &ActivityOperationPreviewRequest,
    ) -> bool {
        self.visible
            && self.selected.as_deref() == Some(activity_id)
            && self.form.is_none()
            && self.object_form.is_none()
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none()
            && self
                .declared_object_description(reference)
                .is_some_and(|description| {
                    ActivityOperationPreviewRequest::from(&description.invocation) == *request
                })
    }

    fn begin_operation_preview(&mut self, reference: String, connected: bool) -> Option<Request> {
        if !self.visible
            || self.form.is_some()
            || self.object_form.is_some()
            || self.object_state.form.is_some()
            || self.execution_limits.form.is_some()
            || self.monetary_budget.form.is_some()
            || self.scheduling_priority.form.is_some()
            || self.capability_policy.form.is_some()
            || self
                .pending
                .as_ref()
                .is_some_and(|action| !matches!(action, Action::OperationPreview { .. }))
        {
            return None;
        }
        let description = self.declared_object_description(&reference)?;
        let request = ActivityOperationPreviewRequest::from(&description.invocation);
        let activity_id = self.selected.clone()?;
        self.operation_preview = None;
        self.begin(
            Action::OperationPreview {
                activity_id,
                reference,
                request,
            },
            connected,
        )
    }

    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
    }

    fn invalidate_operation_preview(&mut self) {
        self.operation_preview = None;
        if matches!(self.pending, Some(Action::OperationPreview { .. })) {
            self.invalidate();
        }
    }

    fn begin(&mut self, action: Action, connected: bool) -> Option<Request> {
        self.invalidate();
        if !connected {
            self.error = Some(fl!("bridge-offline"));
            return None;
        }
        self.error = None;
        self.pending = Some(action.clone());
        Some(Request {
            generation: self.generation,
            action,
        })
    }

    fn refresh(&mut self, connected: bool) -> Option<Request> {
        if self.pending.is_some()
            || self.form.is_some()
            || self.object_form.is_some()
            || self.object_state.form.is_some()
            || self.execution_limits.form.is_some()
            || self.monetary_budget.form.is_some()
            || self.scheduling_priority.form.is_some()
            || self.capability_policy.form.is_some()
        {
            return None;
        }
        let action = self
            .selected
            .clone()
            .map(Action::Get)
            .unwrap_or(Action::List(self.filter));
        self.begin(action, connected)
    }

    fn clear_detail(&mut self) {
        self.invalidate();
        self.selected = None;
        self.detail = None;
        self.detail_tab = DetailTab::Progress;
        self.expanded_run = None;
        self.receipts = None;
        self.continuity = continuity::State::default();
        self.object_state = object_state::State::default();
        self.execution_limits = execution_limits::State::default();
        self.monetary_budget = monetary_budget::State::default();
        self.scheduling_priority = scheduling_priority::State::default();
        self.automatic_work = automatic_work::State::default();
        self.capability_policy = capability_policy::State::default();
        self.form = None;
        self.object_form = None;
        self.objects = None;
        self.operation_preview = None;
        self.refresh_objects_after_detail = false;
        self.completion_note.clear();
        self.prompt.clear();
        self.continue_session = None;
        self.error = None;
        self.notice = None;
    }

    pub(crate) fn update(&mut self, message: Message, connected: bool) -> Option<Request> {
        if self.automatic_work.is_editing() && !matches!(&message,
            Message::AutomaticWork(_) | Message::Loaded {..} | Message::Back | Message::Open(_)
                | Message::Show | Message::New)
        {
            return None;
        }
        match message {
            Message::Loaded { generation, result } => {
                return self.loaded(generation, result, connected);
            }
            Message::Show => {
                self.visible = true;
                return self.refresh(connected);
            }
            Message::Back => {
                self.clear_detail();
                return self.refresh(connected);
            }
            Message::Open(id) => {
                self.clear_detail();
                self.selected = Some(id.clone());
                return self.begin(Action::Get(id), connected);
            }
            Message::New => {
                self.clear_detail();
                self.form = Some(ActivityCreateRequest::default());
            }
            Message::Tick => {
                if self.should_poll() {
                    return self.refresh(connected);
                }
            }
            Message::Refresh => return self.refresh(connected),
            Message::DetailTab(tab) if self.detail_navigation_enabled() => {
                self.detail_tab = tab;
                if tab == DetailTab::History && self.receipts.is_none() {
                    return self.begin(Action::Receipts(self.selected.clone()?), connected);
                }
            }
            Message::DetailTab(_) => {}
            Message::ToggleRun(id) => {
                if self.detail_tab != DetailTab::History {
                    if !self.detail_navigation_enabled() {
                        return None;
                    }
                    self.detail_tab = DetailTab::History;
                    self.expanded_run = Some(id);
                    if self.receipts.is_none() {
                        return self.begin(Action::Receipts(self.selected.clone()?), connected);
                    }
                } else {
                    self.expanded_run = (self.expanded_run.as_deref() != Some(id.as_str())).then_some(id);
                }
            }
            Message::PreviewObjectOperation(reference) => {
                return self.begin_operation_preview(reference, connected);
            }
            Message::Continuity(message) => {
                return self.update_continuity(message, connected);
            }
            Message::CapabilityPolicy(message) => {
                return self.update_capability_policy(message, connected);
            }
            Message::ExecutionLimits(message) => {
                if self.capability_policy.form.is_none()
                    && self.monetary_budget.form.is_none()
                    && self.scheduling_priority.form.is_none()
                {
                    return self.update_execution_limits(message, connected);
                }
            }
            Message::MonetaryBudget(message) => {
                if self.execution_limits.form.is_none()
                    && self.scheduling_priority.form.is_none()
                    && self.capability_policy.form.is_none()
                {
                    return self.update_monetary_budget(message, connected);
                }
            }
            Message::SchedulingPriority(message) => {
                if self.execution_limits.form.is_none()
                    && self.monetary_budget.form.is_none()
                    && self.capability_policy.form.is_none()
                {
                    return self.update_scheduling_priority(message, connected);
                }
            }
            Message::AutomaticWork(message) => return self.update_automatic_work(message,connected),
            Message::ObjectState(message) => {
                if self.execution_limits.form.is_none()
                    && self.monetary_budget.form.is_none()
                    && self.scheduling_priority.form.is_none()
                    && self.capability_policy.form.is_none()
                {
                    return self.update_object_state(message, connected);
                }
            }
            Message::Field(field, value) => {
                if !self.can_edit_forms()
                    || self.object_state.form.is_some()
                    || self.execution_limits.form.is_some()
                    || self.monetary_budget.form.is_some()
                    || self.scheduling_priority.form.is_some()
                    || self.capability_policy.form.is_some()
                {
                    return None;
                }
                if matches!(field, Field::CompletionNote | Field::Prompt) || self.form.is_some() {
                    self.invalidate_operation_preview();
                }
                match field {
                    Field::CompletionNote => self.completion_note = value,
                    Field::Prompt => self.prompt = value,
                    _ => {
                        if let Some(form) = &mut self.form {
                            match field {
                                Field::Title => form.title = value,
                                Field::Goal => form.goal = value,
                                Field::Criteria => form.completion_criteria = value,
                                Field::Boundaries => form.boundaries = value,
                                _ => {}
                            }
                        }
                    }
                }
            }
            Message::ObjectField(field, value) => {
                if !self.can_edit_forms()
                    || self.object_state.form.is_some()
                    || self.execution_limits.form.is_some()
                    || self.monetary_budget.form.is_some()
                    || self.scheduling_priority.form.is_some()
                    || self.capability_policy.form.is_some()
                {
                    return None;
                }
                if self.object_form.is_some() {
                    self.invalidate_operation_preview();
                }
                if let Some(form) = &mut self.object_form {
                    match field {
                        ObjectField::Label => form.label = value,
                        ObjectField::AppId => form.object.app_id = value,
                        ObjectField::ObjectType => form.object.object_type = value,
                        ObjectField::ObjectId => form.object.object_id = value,
                        ObjectField::Revision => {
                            form.object.revision = (!value.is_empty()).then_some(value);
                        }
                    }
                }
            }
            _ if self.pending.is_some() => {}
            _ if self.object_state.form.is_some() => {}
            _ if self.execution_limits.form.is_some() => {}
            _ if self.monetary_budget.form.is_some() => {}
            _ if self.scheduling_priority.form.is_some() => {}
            _ if self.capability_policy.form.is_some() => {}
            _ if self.object_form.is_some()
                && !matches!(&message, Message::AttachObject | Message::DiscardObject) => {}
            Message::RefreshReceipts => {
                if !self.visible || self.form.is_some() || self.object_form.is_some() {
                    return None;
                }
                let id = self.selected.clone()?;
                self.receipts = None;
                return self.begin(Action::Receipts(id), connected);
            }
            Message::DescribeObjects => {
                let id = self.selected.clone()?;
                self.objects = None;
                self.operation_preview = None;
                self.refresh_objects_after_detail = true;
                return self.begin(Action::Objects(id), connected);
            }
            Message::NewObject => {
                if self.form.is_some() {
                    return None;
                }
                if self
                    .detail
                    .as_ref()
                    .is_some_and(|detail| editable(detail.activity.state))
                {
                    self.operation_preview = None;
                    self.object_form = Some(ActivityObjectAttachRequest::default());
                    self.error = None;
                } else {
                    self.error = Some(fl!("activity-object-readonly"));
                }
            }
            Message::DiscardObject => {
                self.object_form = None;
                self.error = None;
                return self.refresh(connected);
            }
            Message::AttachObject => {
                let form = self.object_form.as_ref()?;
                let detail = self.detail.as_ref()?;
                if !editable(detail.activity.state) {
                    self.error = Some(fl!("activity-object-readonly"));
                    return None;
                }
                if form.label.trim().is_empty()
                    || form.object.app_id.trim().is_empty()
                    || form.object.object_type.trim().is_empty()
                    || form.object.object_id.is_empty()
                {
                    self.error = Some(fl!("activity-object-required"));
                    return None;
                }
                let action = Action::AttachObject(detail.activity.id.clone(), form.clone());
                self.refresh_objects_after_detail = true;
                return self.begin(action, connected);
            }
            Message::FilterMenu(open) => self.filter_open = open,
            Message::Filter(filter) => {
                self.filter_open = false;
                self.filter = filter;
                return self.refresh(connected);
            }
            Message::Edit => {
                if let Some(detail) = &self.detail
                    && editable(detail.activity.state)
                {
                    self.operation_preview = None;
                    let activity = &detail.activity;
                    self.form = Some(ActivityCreateRequest {
                        title: activity.title.clone(),
                        goal: activity.goal.clone(),
                        completion_criteria: activity.completion_criteria.clone(),
                        boundaries: activity.boundaries.clone(),
                        resources: activity.resources.clone(),
                    });
                    self.error = None;
                }
            }
            Message::Discard => {
                self.form = None;
                self.error = None;
                return self.refresh(connected);
            }
            Message::AddResource => {
                if let Some(form) = &mut self.form {
                    form.resources.push(ActivityResource::default());
                }
            }
            Message::ResourceLabel(index, value) => {
                if let Some(resource) = self
                    .form
                    .as_mut()
                    .and_then(|form| form.resources.get_mut(index))
                {
                    resource.label = value;
                }
            }
            Message::ResourceReference(index, value) => {
                if let Some(resource) = self
                    .form
                    .as_mut()
                    .and_then(|form| form.resources.get_mut(index))
                {
                    resource.reference = value;
                }
            }
            Message::RemoveResource(index) => {
                if let Some(form) = &mut self.form
                    && index < form.resources.len()
                {
                    form.resources.remove(index);
                }
            }
            Message::Save => {
                let form = self.form.as_ref()?;
                if form.title.trim().is_empty() || form.goal.trim().is_empty() {
                    self.error = Some(fl!("activity-required"));
                    return None;
                }
                if form.resources.iter().any(|resource| {
                    resource.label.trim().is_empty() || resource.reference.trim().is_empty()
                }) {
                    self.error = Some(fl!("activity-resource-required"));
                    return None;
                }
                let action = match &self.selected {
                    Some(id) => Action::Update(
                        id.clone(),
                        ActivityUpdateRequest {
                            title: Some(form.title.clone()),
                            goal: Some(form.goal.clone()),
                            completion_criteria: Some(form.completion_criteria.clone()),
                            boundaries: Some(form.boundaries.clone()),
                            resources: Some(form.resources.clone()),
                        },
                    ),
                    None => Action::Create(form.clone()),
                };
                return self.begin(action, connected);
            }
            Message::Transition(state) => {
                let id = self.selected.clone()?;
                if state == ActivityState::Completed && self.completion_note.trim().is_empty() {
                    self.error = Some(fl!("activity-completion-required"));
                    return None;
                }
                return self.begin(
                    Action::Transition(
                        id,
                        ActivityTransitionRequest {
                            state,
                            completion_note: (state == ActivityState::Completed)
                                .then(|| self.completion_note.trim().to_string()),
                        },
                    ),
                    connected,
                );
            }
            Message::UseSession(session) => {
                if session
                    .as_deref()
                    .is_none_or(|id| self.session_title(id).is_some())
                {
                    self.continue_session = session;
                }
            }
            Message::Run => {
                let id = self.selected.clone()?;
                return self.begin(
                    Action::Run(
                        id,
                        ActivityRunRequest {
                            prompt: (!self.prompt.trim().is_empty())
                                .then(|| self.prompt.trim().to_string()),
                            session_id: self.continue_session.clone(),
                            ..ActivityRunRequest::default()
                        },
                    ),
                    connected,
                );
            }
            Message::CancelJob(id) | Message::RetryJob(id) if !self.has_job(&id) => {}
            Message::CancelJob(id) => return self.begin(Action::CancelJob(id), connected),
            Message::RetryJob(id) => return self.begin(Action::RetryJob(id), connected),
        }
        None
    }

    fn has_job(&self, id: &str) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|detail| detail.jobs.iter().any(|job| job.id == id))
    }

    fn loaded(
        &mut self,
        generation: u64,
        result: Result<Response, String>,
        connected: bool,
    ) -> Option<Request> {
        if generation != self.generation {
            return None;
        }
        let pending = self.pending.take()?;
        if let Action::OperationPreview {
            activity_id,
            reference,
            request,
        } = &pending
            && !self.preview_context_matches(activity_id, reference, request)
        {
            return None;
        }
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                self.error = Some(error);
                return None;
            }
        };
        match (pending, response) {
            (Action::List(_), Response::List(response)) => self.list = response.activities,
            (Action::ExportContinuity(id), Response::ContinuityDocument(document)) => {
                self.continuity_exported(&id, *document);
            }
            (
                Action::ImportContinuity { request, document },
                Response::ContinuityImported(acknowledgement),
            ) => {
                return self.continuity_imported(&request, &document, *acknowledgement, connected);
            }
            (Action::GetCapabilityPolicy(id), Response::CapabilityPolicy(response)) => {
                self.capability_policy_loaded(&id, response);
            }
            (
                Action::SetCapabilityPolicy {
                    activity_id,
                    request,
                    previous,
                },
                Response::CapabilityPolicySaved(policy),
            ) => {
                return self.capability_policy_saved(
                    &activity_id,
                    &request,
                    previous.as_deref(),
                    *policy,
                    connected,
                );
            }
            (
                Action::EnableCapabilityPolicy {
                    activity_id,
                    request,
                    previous,
                },
                Response::CapabilityPolicySaved(policy),
            ) => {
                return self.capability_policy_enabled(
                    &activity_id,
                    &request,
                    &previous,
                    *policy,
                    connected,
                );
            }
            (Action::GetExecutionLimits(id), Response::ExecutionLimits(response)) => {
                self.execution_limits_loaded(&id, response);
            }
            (
                Action::SetExecutionLimits {
                    activity_id,
                    request,
                    previous,
                },
                Response::ExecutionLimitsSaved(limits),
            ) => {
                return self.execution_limits_saved(
                    &activity_id,
                    &request,
                    previous.as_deref(),
                    *limits,
                    connected,
                );
            }
            (
                Action::EnableExecutionLimits {
                    activity_id,
                    request,
                    previous,
                },
                Response::ExecutionLimitsSaved(limits),
            ) => {
                return self.execution_limits_enabled(
                    &activity_id,
                    &request,
                    &previous,
                    *limits,
                    connected,
                );
            }
            (Action::GetMonetaryBudget(id), Response::MonetaryBudget(response)) => {
                self.monetary_budget_loaded(&id, response);
            }
            (
                Action::SetMonetaryBudget {
                    activity_id,
                    request,
                    previous,
                },
                Response::MonetaryBudgetSaved(budget),
            ) => {
                return self.monetary_budget_saved(
                    &activity_id,
                    &request,
                    previous.as_deref(),
                    *budget,
                    connected,
                );
            }
            (
                Action::EnableMonetaryBudget {
                    activity_id,
                    request,
                    previous,
                },
                Response::MonetaryBudgetSaved(budget),
            ) => {
                return self.monetary_budget_enabled(
                    &activity_id,
                    &request,
                    &previous,
                    *budget,
                    connected,
                );
            }
            (Action::GetSchedulingPriority(id), Response::SchedulingPriority(response)) => {
                self.scheduling_priority_loaded(&id, response);
            }
            (Action::GetAutomaticWork(id),Response::AutomaticWork(response)) => {
                self.automatic_work_loaded(&id,*response);
            }
            (Action::SetAutomaticWork {activity_id,request},Response::AutomaticWorkSaved(work)) => {
                return self.automatic_work_configured(&activity_id,&request,*work,connected);
            }
            (Action::EnableAutomaticWork {activity_id,request},Response::AutomaticWorkSaved(work)) => {
                return self.automatic_work_enabled(&activity_id,&request,*work,connected);
            }
            (
                Action::SetSchedulingPriority {
                    activity_id,
                    request,
                    previous,
                },
                Response::SchedulingPrioritySaved(policy),
            ) => {
                return self.scheduling_priority_saved(
                    &activity_id,
                    &request,
                    previous.as_deref(),
                    *policy,
                    connected,
                );
            }
            (Action::ObjectStateList { activity_id, query }, Response::ObjectState(response)) => {
                self.object_state_loaded(&activity_id, &query, response)
            }
            (
                Action::RecordObjectState {
                    activity_id,
                    request,
                },
                Response::ObjectStateRecorded(entry),
            ) => {
                return self.object_state_recorded(&activity_id, &request, *entry, connected);
            }
            (Action::Receipts(id), Response::Receipts(receipts))
                if self.selected.as_deref() == Some(id.as_str())
                    && receipts.matches_activity(&id) =>
            {
                self.receipts = Some(receipts);
            }
            (Action::Get(id), Response::Detail(mut detail)) if detail.activity.id == id => {
                if self.objects.is_some()
                    && self.detail.as_ref().is_some_and(|previous| {
                        previous.activity.resources != detail.activity.resources
                    })
                {
                    self.objects = None;
                    self.operation_preview = None;
                    self.refresh_objects_after_detail = true;
                }
                let automatic_work = detail.automatic_work.take();
                self.detail = Some(*detail);
                if !self.automatic_work.is_editing() {
                    match automatic_work {
                        Some(Ok(response)) => self.automatic_work_loaded(&id, response),
                        Some(Err(error)) => {
                            self.automatic_work.response = None;
                            self.automatic_work.load_error = Some(error);
                        }
                        None => {}
                    }
                }
                if self.refresh_objects_after_detail {
                    return self.begin(Action::Objects(id), connected);
                }
            }
            (Action::Objects(id), Response::Objects(objects)) if objects.activity_id == id => {
                self.operation_preview = None;
                self.objects = Some(objects);
                self.refresh_objects_after_detail = false;
            }
            (Action::AttachObject(id, _), Response::Saved(activity)) if activity.id == id => {
                self.object_form = None;
                self.objects = None;
                self.operation_preview = None;
                self.detail = None;
                self.refresh_objects_after_detail = true;
                return self.refresh(connected);
            }
            (
                Action::OperationPreview {
                    reference, request, ..
                },
                Response::OperationPreview(preview),
            ) => {
                if preview.is_metadata_only()
                    && preview.app_id == request.app_id
                    && preview.operation == request.operation
                {
                    self.operation_preview = Some(OperationPreviewView {
                        reference,
                        request,
                        preview: *preview,
                    });
                } else {
                    self.error = Some(fl!("activity-preview-invalid"));
                }
            }
            (Action::Create(_), Response::Saved(activity)) => {
                return self.saved(*activity, connected);
            }
            (Action::Update(id, _) | Action::Transition(id, _), Response::Saved(activity))
                if activity.id == id =>
            {
                return self.saved(*activity, connected);
            }
            (Action::Run(_, _) | Action::RetryJob(_), Response::Work(work))
                if work
                    .activity_id
                    .as_ref()
                    .is_none_or(|id| self.selected.as_ref() == Some(id)) =>
            {
                self.notice = Some(fl!(
                    "activity-work-accepted",
                    id = work.id,
                    status = job_status(&work.status)
                ));
                self.prompt.clear();
                return self.refresh(connected);
            }
            (Action::CancelJob(id), Response::JobCancellation(response)) if response.id == id => {
                let notice = fl!(
                    "activity-job-status",
                    id = response.id,
                    status = job_status(&response.status)
                );
                self.notice = Some(match response.reason {
                    Some(reason) => format!("{notice}: {reason}"),
                    None => notice,
                });
                return self.refresh(connected);
            }
            _ => self.error = Some(fl!("activity-invalid-response")),
        }
        None
    }

    fn saved(&mut self, activity: ActivityView, connected: bool) -> Option<Request> {
        self.operation_preview = None;
        if self.objects.is_some()
            && self
                .detail
                .as_ref()
                .is_none_or(|previous| previous.activity.resources != activity.resources)
        {
            self.objects = None;
            self.refresh_objects_after_detail = true;
        }
        self.selected = Some(activity.id);
        self.detail = None;
        self.form = None;
        self.completion_note.clear();
        self.refresh(connected)
    }

    pub(crate) fn view(&self, connected: bool) -> Element<'_, AppMessage> {
        let available = connected && self.pending.is_none();
        let idle = self.form.is_none()
            && self.object_form.is_none()
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none();

        // Linear-style compact segmented state filter in the header
        let mut filter_row = Row::new().spacing(2);
        for (opt, label) in [
            (None, fl!("activity-all")),
            (Some(ActivityState::Active), fl!("activity-active")),
            (Some(ActivityState::Paused), fl!("activity-paused")),
            (Some(ActivityState::Completed), fl!("activity-done")),
        ] {
            let active = self.filter == opt;
            filter_row = filter_row.push(
                button::custom(text(label).size(12.5).font(medium()))
                    .padding([5, 11])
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
                    .on_press_maybe(available.then_some(AppMessage::Activities(Message::Filter(opt)))),
            );
        }
        let filter_bar = container(filter_row)
            .padding(3)
            .class(theme::Container::custom(|t| {
                let p = styles::palette(t);
                cosmic::widget::container::Style {
                    background: Some(Background::Color(p.secondary)),
                    border: Border {
                        radius: 8.0.into(),
                        width: 1.0,
                        color: p.border,
                    },
                    ..Default::default()
                }
            }));

        let import_btn = button::custom(icons::lucide(icons::DOWNLOAD, 14))
            .padding([7, 9])
            .class(styles::btn(if self.continuity.is_panel_open() {
                Btn::Secondary
            } else {
                Btn::Ghost
            }))
            .on_press_maybe(available.then_some(AppMessage::Activities(Message::Continuity(
                continuity::Message::TogglePanel,
            ))));

        let refresh_btn = button::custom(icons::lucide(icons::REFRESH_CW, 14))
            .padding([7, 9])
            .class(styles::btn(Btn::Ghost))
            .on_press_maybe(available.then_some(AppMessage::Activities(Message::Refresh)));

        let mut header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text(fl!("activities")).size(20.0).font(semibold()))
            .push(widget::space::horizontal())
            .push(filter_bar)
            .push(import_btn)
            .push(refresh_btn);
        if !connected || self.error.is_some() {
            header = header.push(sm_button(None, fl!("reconnect"), Btn::Outline, Some(AppMessage::Reconnect)));
        }
        header = header.push(sm_button(
            Some(icons::PLUS),
            fl!("new"),
            Btn::Primary,
            (idle && self.pending.is_none()).then_some(AppMessage::Activities(Message::New)),
        ));

        let mut content = Column::new().spacing(18).max_width(1040).push(header);
        if !connected {
            content = content.push(muted(fl!("bridge-offline"), 13.0));
        }
        if let Some(error) = &self.error {
            content = content.push(colored(error.as_str(), 13.0, styles::active().destructive));
        }
        if let Some(notice) = &self.notice {
            content = content.push(muted(notice.as_str(), 13.0));
        }
        if self.continuity.is_panel_open() {
            content = content.push(self.continuity_import_view(available));
        }

        if let Some(form) = &self.form {
            content = content.push(container(panel(self.form_view(form, available))).max_width(720));
        } else if let Some(form) = &self.object_form {
            content = content.push(container(panel(self.object_form_view(form, available))).max_width(720));
        } else if self.list.is_empty() && self.detail.is_none() && self.selected.is_none() {
            if self.pending.is_some() {
                content = content.push(
                    container(muted(fl!("loading"), 13.5))
                        .center_x(Length::Fill)
                        .padding([48, 16])
                        .width(Length::Fill),
                );
            } else {
                let icon = icons::lucide(icons::TARGET, 26).class(theme::Svg::Custom(std::rc::Rc::new(
                    |t: &cosmic::Theme| cosmic::iced::widget::svg::Style {
                        color: Some(styles::palette(t).muted_foreground),
                    },
                )));
                let empty_msg = if self.filter.is_some() {
                    fl!("activities-no-match")
                } else {
                    fl!("activities-none")
                };
                let mut empty = Column::new()
                    .spacing(10)
                    .align_x(Alignment::Center)
                    .push(icon)
                    .push(muted(empty_msg, 14.0));
                if self.filter.is_none() {
                    empty = empty.push(sm_button(
                        Some(icons::PLUS),
                        fl!("activity-new"),
                        Btn::Outline,
                        (idle && self.pending.is_none()).then_some(AppMessage::Activities(Message::New)),
                    ));
                }
                content = content.push(
                    container(empty)
                        .padding([52, 16])
                        .width(Length::Fill)
                        .center_x(Length::Fill)
                        .class(theme::Container::custom(styles::card)),
                );
            }
        } else if self.detail.is_some() || self.selected.is_some() {
            let side: Element<'_, AppMessage> = if let Some(detail) = &self.detail {
                panel(self.detail_view(detail, available))
            } else {
                panel(muted(fl!("activity-loading"), 13.5).into())
            };
            content = content.push(
                Row::new()
                    .spacing(18)
                    .align_y(Alignment::Start)
                    .push(container(self.list_view(available)).width(Length::Fixed(280.0)))
                    .push(container(side).width(Length::Fill)),
            );
        } else {
            content = content.push(self.list_view(available));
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

    fn list_view(&self, _available: bool) -> Element<'_, AppMessage> {
        let mut cards = Column::new().spacing(8).width(Length::Fill);
        for activity in &self.list {
            let goal: String = activity.goal.chars().take(100).collect();
            let head = Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(text(&activity.title).size(14.0).font(medium()).width(Length::Fill))
                .push(state_badge(activity.state));
            let mut summary = Column::new().spacing(4).push(head);
            if !goal.trim().is_empty() {
                summary = summary.push(muted(goal, 12.5).line_height(LineHeight::Absolute(17.0.into())));
            }
            cards = cards.push(
                button::custom(summary)
                    .width(Length::Fill)
                    .padding([12, 14])
                    .class(styles::select_card(self.selected.as_deref() == Some(activity.id.as_str())))
                    .on_press(AppMessage::Activities(Message::Open(activity.id.clone()))),
            );
        }
        cards.into()
    }
    fn form_view<'a>(
        &'a self,
        form: &'a ActivityCreateRequest,
        available: bool,
    ) -> Element<'a, AppMessage> {
        let mut content = Column::new()
            .spacing(12)
            .push(
                text(if self.selected.is_some() {
                    fl!("activity-edit")
                } else {
                    fl!("activity-new")
                })
                .size(18.0),
            )
            .push(field(fl!("activity-title"), &form.title, Field::Title))
            .push(field(fl!("activity-goal"), &form.goal, Field::Goal))
            .push(field(
                fl!("activity-criteria"),
                &form.completion_criteria,
                Field::Criteria,
            ))
            .push(field(
                fl!("activity-boundaries"),
                &form.boundaries,
                Field::Boundaries,
            ))
            .push(text(fl!("activity-boundaries-hint")).size(12.0))
            .push(text(fl!("activity-resources")).size(16.0));
        for (index, resource) in form.resources.iter().enumerate() {
            content = content.push(
                Row::new()
                    .spacing(8)
                    .push(
                        widget::text_input(fl!("activity-resource-label"), &resource.label)
                            .on_input(move |value| {
                                AppMessage::Activities(Message::ResourceLabel(index, value))
                            }),
                    )
                    .push(
                        widget::text_input(fl!("activity-resource-reference"), &resource.reference)
                            .on_input(move |value| {
                                AppMessage::Activities(Message::ResourceReference(index, value))
                            }),
                    )
                    .push(control(
                        fl!("activity-remove"),
                        Message::RemoveResource(index),
                        self.pending.is_none(),
                    )),
            );
        }
        content
            .push(text(fl!("activity-resources-hint")).size(12.0))
            .push(control(
                fl!("activity-add-resource"),
                Message::AddResource,
                self.pending.is_none(),
            ))
            .push(
                Row::new()
                    .spacing(8)
                    .push(control(fl!("activity-save"), Message::Save, available))
                    .push(control(
                        fl!("cancel"),
                        Message::Discard,
                        self.pending.is_none(),
                    )),
            )
            .into()
    }

    fn detail_view<'a>(
        &'a self,
        detail: &'a ActivityDetailResponse,
        available: bool,
    ) -> Element<'a, AppMessage> {
        let activity = &detail.activity;
        let automatic_work_available = available && self.object_state.form.is_none()
            && self.execution_limits.form.is_none() && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none() && self.capability_policy.form.is_none()
            && !self.continuity.is_editing();
        let available = available && !self.automatic_work.is_editing();
        let capability_policy_available = available
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none();
        let continuity_available = available
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none();
        let scheduling_priority_available = available
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.capability_policy.form.is_none();
        let execution_limits_available = available
            && self.object_state.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none();
        let monetary_budget_available = available
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none();
        let object_state_available = available
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none()
            && self.capability_policy.form.is_none();
        let available = available
            && self.object_state.form.is_none()
            && self.execution_limits.form.is_none()
            && self.monetary_budget.form.is_none()
            && self.scheduling_priority.form.is_none();
        let available = available && self.capability_policy.form.is_none();
        let mut content = Column::new()
            .spacing(12)
            .push(text(&activity.title).size(22.0))
            .push(text(state_label(activity.state)).size(13.0))
            .push(self.detail_tabs());
        if self.detail_tab == DetailTab::Progress {
            return content
                .push(section(fl!("activity-goal"), &activity.goal))
                .push(attention_view(detail, true))
                .push(self.progress_view(detail, automatic_work_available))
                .push(self.manual_run_view(detail, available))
                .into();
        }
        if self.detail_tab == DetailTab::History {
            return content.push(self.history_view(detail, available)).push(attention_view(detail, false)).into();
        }
        content = content
            .push(text(&activity.id).size(11.0))
            .push(
                text(fl!(
                    "activity-updated",
                    created = activity.created_at.clone(),
                    updated = activity.updated_at.clone()
                ))
                .size(11.0),
            )
            .push(section(fl!("activity-goal"), &activity.goal))
            .push(section(
                fl!("activity-criteria"),
                &activity.completion_criteria,
            ))
            .push(section(fl!("activity-boundaries"), &activity.boundaries))
            .push(text(fl!("activity-boundaries-hint")).size(12.0));
        if let Some(note) = &activity.completion_note {
            content = content.push(section(fl!("activity-completion-note"), note));
        }
        let mut controls = Row::new().spacing(8);
        match activity.state {
            ActivityState::Active => {
                controls = controls.push(control(
                    fl!("activity-pause"),
                    Message::Transition(ActivityState::Paused),
                    available,
                ))
            }
            ActivityState::Paused => {
                controls = controls.push(control(
                    fl!("activity-resume"),
                    Message::Transition(ActivityState::Active),
                    available,
                ))
            }
            ActivityState::Completed | ActivityState::Cancelled => {
                controls = controls.push(control(
                    fl!("activity-reopen"),
                    Message::Transition(ActivityState::Active),
                    available,
                ))
            }
        }
        if editable(activity.state) {
            controls = controls
                .push(control(fl!("activity-edit"), Message::Edit, available))
                .push(destructive(
                    fl!("activity-cancel"),
                    Message::Transition(ActivityState::Cancelled),
                    available,
                ));
        }
        content = content
            .push(controls)
            .push(text(fl!("activity-pause-hint")).size(12.0));
        if editable(activity.state) {
            content = content
                .push(field(
                    fl!("activity-completion-note"),
                    &self.completion_note,
                    Field::CompletionNote,
                ))
                .push(text(fl!("activity-completion-hint")).size(12.0))
                .push(control(
                    fl!("activity-complete"),
                    Message::Transition(ActivityState::Completed),
                    available && !self.completion_note.trim().is_empty(),
                ));
        }
        content = content.push(text(fl!("activity-resources")).size(18.0));
        if activity.resources.is_empty() {
            content = content.push(text(fl!("activity-no-resources")).size(12.0));
        }
        for resource in &activity.resources {
            content = content.push(section(resource.label.clone(), &resource.reference));
        }
        content = content
            .push(text(fl!("activity-resources-hint")).size(12.0))
            .push(self.continuity_export_view(detail, continuity_available))
            .push(self.object_resources_view(editable(activity.state), available))
            .push(self.object_state_view(detail, object_state_available))
            .push(self.execution_limits_view(detail, execution_limits_available))
            .push(self.monetary_budget_view(detail, monetary_budget_available))
            .push(self.scheduling_priority_view(detail, scheduling_priority_available))
            .push(self.automatic_work_view(detail, automatic_work_available))
            .push(self.capability_policy_view(detail, capability_policy_available));
        content.into()
    }

    fn manual_run_view<'a>(&'a self, detail: &'a ActivityDetailResponse, available: bool) -> Element<'a, AppMessage> {
        let mut content = Column::new().spacing(8)
            .push(text(fl!("activity-work")).size(18.0))
            .push(text(fl!("activity-work-hint")).size(12.0));
        if detail.activity.state == ActivityState::Active {
            content = content
                .push(field(fl!("activity-prompt"), &self.prompt, Field::Prompt))
                .push(
                    text(match &self.continue_session {
                        Some(session) => fl!("activity-continuing-session", id = session.clone()),
                        None => fl!("activity-new-work-session"),
                    })
                    .size(12.0),
                )
                .push(
                    Row::new()
                        .spacing(8)
                        .push(control(fl!("activity-start-work"), Message::Run, available))
                        .push(control(
                            fl!("activity-use-new-session"),
                            Message::UseSession(None),
                            available && self.continue_session.is_some(),
                        )),
                );
        } else {
            content = content.push(text(fl!("activity-work-inactive")).size(12.0));
        }
        for session in &detail.sessions {
            content = content.push(
                Row::new()
                    .spacing(8)
                    .push(text(session).size(12.0).width(Length::Fill))
                    .push(
                        button::text(fl!("activity-open-session"))
                            .on_press(AppMessage::OpenActivitySession(session.clone())),
                    )
                    .push(control(
                        fl!("activity-use-session"),
                        Message::UseSession(Some(session.clone())),
                        available && detail.activity.state == ActivityState::Active,
                    )),
            );
        }
        content.into()
    }

    fn receipts_view<'a>(&'a self, detail: &'a ActivityDetailResponse, available: bool) -> Element<'a, AppMessage> {
        let mut content = Column::new()
            .spacing(12)
            .push(text(fl!("activity-history-receipts")).size(18.0))
            .push(text(fl!("activity-receipts-caveat")).size(12.0))
            .push(control(
                fl!("activity-receipts-refresh"),
                Message::RefreshReceipts,
                available,
            ));
        let Some(receipts) = &self.receipts else {
            return content
                .push(text(fl!("activity-receipts-load-hint")).size(12.0))
                .into();
        };
        if receipts.receipts.is_empty() {
            content = content.push(text(fl!("activity-receipts-empty")).size(12.0));
        }
        let reports = self.automatic_work.response.as_ref().map_or(&[][..], |view| view.history.as_slice());
        for receipt in receipts.receipts.iter().filter(|receipt| receipt.job_id.as_deref().is_none_or(|id| {
            !detail.jobs.iter().any(|job| job.id == id) && !reports.iter().any(|record| record.job_id == id)
        })) {
            content = content.push(receipt_view(receipt));
        }
        if receipts.receipts.len() >= 100 {
            content = content.push(text(fl!("activity-receipts-limit")).size(12.0));
        }
        content.into()
    }

    fn object_form_view<'a>(
        &'a self,
        form: &'a ActivityObjectAttachRequest,
        available: bool,
    ) -> Element<'a, AppMessage> {
        Column::new()
            .spacing(12)
            .push(text(fl!("activity-object-attach")).size(18.0))
            .push(text(fl!("activity-object-attach-hint")).size(12.0))
            .push(object_field(
                fl!("activity-resource-label"),
                &form.label,
                ObjectField::Label,
            ))
            .push(object_field(
                fl!("activity-object-app-id"),
                &form.object.app_id,
                ObjectField::AppId,
            ))
            .push(object_field(
                fl!("activity-object-type"),
                &form.object.object_type,
                ObjectField::ObjectType,
            ))
            .push(object_field(
                fl!("activity-object-id"),
                &form.object.object_id,
                ObjectField::ObjectId,
            ))
            .push(object_field(
                fl!("activity-object-revision"),
                form.object.revision.as_deref().unwrap_or_default(),
                ObjectField::Revision,
            ))
            .push(text(fl!("activity-object-declaration-hint")).size(12.0))
            .push(
                Row::new()
                    .spacing(8)
                    .push(control(
                        fl!("activity-object-attach"),
                        Message::AttachObject,
                        available,
                    ))
                    .push(control(
                        fl!("cancel"),
                        Message::DiscardObject,
                        self.pending.is_none(),
                    )),
            )
            .into()
    }

    fn object_resources_view(&self, can_attach: bool, available: bool) -> Element<'_, AppMessage> {
        let mut content = Column::new()
            .spacing(12)
            .push(text(fl!("activity-object-declarations")).size(18.0))
            .push(text(fl!("activity-object-declaration-hint")).size(12.0))
            .push(
                Row::new()
                    .spacing(8)
                    .push(control(
                        fl!("activity-object-describe"),
                        Message::DescribeObjects,
                        available,
                    ))
                    .push(control(
                        fl!("activity-object-attach"),
                        Message::NewObject,
                        available && can_attach,
                    )),
            );
        let Some(objects) = &self.objects else {
            return content
                .push(text(fl!("activity-object-describe-hint")).size(12.0))
                .into();
        };
        if objects.objects.is_empty() {
            content = content.push(text(fl!("activity-object-empty")).size(12.0));
        }
        for object in &objects.objects {
            let status = match object.status {
                ActivityObjectStatus::Declared => fl!("activity-object-declared"),
                ActivityObjectStatus::Unavailable => fl!("activity-object-unavailable"),
                ActivityObjectStatus::Invalid => fl!("activity-object-invalid"),
            };
            let mut card = Column::new()
                .spacing(6)
                .push(text(&object.label).size(15.0))
                .push(text(status).size(13.0))
                .push(text(&object.reference).size(12.0));
            if let Some(error) = &object.error {
                card = card.push(error_card(error));
            }
            if object.status == ActivityObjectStatus::Declared
                && let Some(description) = &object.description
            {
                if description.reference != object.reference {
                    card = card.push(section(
                        fl!("activity-object-canonical-reference"),
                        &description.reference,
                    ));
                }
                card = card
                    .push(
                        text(format!(
                            "{} · {}",
                            description.app_name, description.app_version
                        ))
                        .size(14.0),
                    )
                    .push(section(
                        description.object_label.clone(),
                        &description.object_summary,
                    ))
                    .push(section(
                        fl!("activity-object-type"),
                        &description.object.object_type,
                    ))
                    .push(section(
                        fl!("activity-object-id"),
                        &description.object.object_id,
                    ));
                if let Some(revision) = &description.object.revision {
                    card = card.push(section(fl!("activity-object-revision"), revision));
                }
                card = card
                    .push(text(fl!("activity-object-operation-hint")).size(12.0))
                    .push(text(object_operation_text(description)).size(12.0))
                    .push(
                        Row::new()
                            .spacing(8)
                            .push(
                                button::text(fl!("activity-object-copy-operation")).on_press(
                                    AppMessage::CopyActivityObjectOperation(
                                        object.reference.clone(),
                                    ),
                                ),
                            )
                            .push(control(
                                fl!("activity-preview-button"),
                                Message::PreviewObjectOperation(object.reference.clone()),
                                available,
                            )),
                    );
                if let Some(preview) = &self.operation_preview
                    && preview.reference == object.reference
                    && preview.request
                        == ActivityOperationPreviewRequest::from(&description.invocation)
                {
                    card = card.push(operation_preview_view(&preview.preview));
                }
            }
            content = content.push(
                container(card)
                    .padding(12)
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::tool_card)),
            );
        }
        content.into()
    }
}

fn operation_preview_view(preview: &ActivityOperationPreview) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(8)
        .push(text(fl!("activity-preview-title")).size(16.0))
        .push(text(fl!("activity-preview-caveat")).size(12.0))
        .push(text(fl!("activity-preview-checks")).size(12.0))
        .push(
            text(format!(
                "{} · {} · {}",
                preview.app_name, preview.app_id, preview.app_version
            ))
            .size(13.0),
        )
        .push(section(
            fl!("activity-preview-digest"),
            &preview.package_digest,
        ))
        .push(
            text(format!(
                "{} ({})",
                preview.operation_label, preview.operation
            ))
            .size(14.0),
        );
    if let Some(notice) = missing_effect_notice(preview) {
        content = content.push(text(notice).size(13.0));
    }
    for effect in &preview.effects {
        content = content.push(declared_effect_view(effect));
    }
    if !preview.unresolved_arguments.is_empty() {
        content = content.push(text(fl!("activity-preview-unresolved-arguments")).size(14.0));
        for argument in &preview.unresolved_arguments {
            content = content.push(text(argument).size(12.0));
        }
    }
    for note in &preview.notes {
        content = content.push(text(note).size(12.0));
    }
    container(content)
        .padding(12)
        .class(theme::Container::custom(styles::tool_card))
        .into()
}

fn missing_effect_notice(preview: &ActivityOperationPreview) -> Option<String> {
    (!preview.effects_declared || preview.effects.is_empty())
        .then(|| fl!("activity-preview-unknown"))
}

fn declared_effect_view(effect: &AppDeclaredEffect) -> Element<'_, AppMessage> {
    let kind = effect_kind_label(effect.kind);
    let recovery = effect_recovery_label(effect.recovery);
    let target_state = match effect.target_state {
        AppEffectTargetState::Requested => fl!("activity-target-requested"),
        AppEffectTargetState::Unspecified => fl!("activity-target-unspecified"),
        AppEffectTargetState::Unresolved => fl!("activity-target-unresolved"),
    };
    let target_kind = match effect.target_kind {
        Some(AppEffectTargetKind::Path) => fl!("activity-target-path"),
        Some(AppEffectTargetKind::Host) => fl!("activity-target-host"),
        Some(AppEffectTargetKind::Name) => fl!("activity-target-name"),
        None => fl!("activity-target-kind-unspecified"),
    };
    let mut content = Column::new()
        .spacing(4)
        .push(text(format!("{kind}: {}", effect.label)).size(14.0))
        .push(text(fl!("activity-preview-recovery", recovery = recovery)).size(12.0))
        .push(
            text(fl!(
                "activity-preview-target-state",
                state = target_state,
                kind = target_kind
            ))
            .size(12.0),
        );
    if let Some(argument) = &effect.target_arg {
        content = content.push(section(fl!("activity-preview-target-argument"), argument));
    }
    content = content.push(text(fl!("activity-preview-target-caveat")).size(12.0));
    for target in &effect.requested_targets {
        content = content.push(text(target).size(12.0));
    }
    content.into()
}

fn effect_kind_label(kind: AppEffectKind) -> String {
    match kind {
        AppEffectKind::Read => fl!("activity-effect-read"),
        AppEffectKind::Create => fl!("activity-effect-create"),
        AppEffectKind::Update => fl!("activity-effect-update"),
        AppEffectKind::Delete => fl!("activity-effect-delete"),
        AppEffectKind::External => fl!("activity-effect-external"),
        AppEffectKind::Execute => fl!("activity-effect-execute"),
    }
}

fn effect_recovery_label(recovery: AppEffectRecovery) -> String {
    match recovery {
        AppEffectRecovery::NotApplicable => fl!("activity-recovery-not-applicable"),
        AppEffectRecovery::Reversible => fl!("activity-recovery-reversible"),
        AppEffectRecovery::Compensatable => fl!("activity-recovery-compensatable"),
        AppEffectRecovery::Irreversible => fl!("activity-recovery-irreversible"),
        AppEffectRecovery::Unknown => fl!("activity-recovery-unknown"),
    }
}

fn receipt_outcome_label(outcome: ActivityReceiptOutcome) -> String {
    match outcome {
        ActivityReceiptOutcome::Returned => fl!("activity-receipt-returned"),
        ActivityReceiptOutcome::ReportedError => fl!("activity-receipt-reported-error"),
        ActivityReceiptOutcome::Indeterminate => fl!("activity-receipt-indeterminate"),
    }
}

fn receipt_view(receipt: &ActivityReceiptView) -> Element<'_, AppMessage> {
    let source = match receipt.source {
        ActivityReceiptSource::CallerReported => fl!("activity-receipt-caller-reported"),
    };
    let mut content = Column::new()
        .spacing(8)
        .push(text(source).size(15.0))
        .push(section(fl!("activity-receipt-id"), &receipt.id))
        .push(section(
            fl!("activity-receipt-recorded"),
            &receipt.received_at,
        ))
        .push(text(fl!("activity-receipt-recorded-hint")).size(12.0))
        .push(receipt_report_view(&receipt.report));
    if let Some(error) = &receipt.declaration_error {
        content = content
            .push(text(fl!("activity-receipt-declaration-unavailable")).size(14.0))
            .push(error_card(error));
    }
    if let Some(declaration) = &receipt.declaration {
        content = content
            .push(text(fl!("activity-receipt-declaration")).size(14.0))
            .push(text(fl!("activity-receipt-declaration-caveat")).size(12.0))
            .push(
                text(format!(
                    "{} · {}",
                    declaration.operation_label, declaration.app_version
                ))
                .size(13.0),
            );
        for effect in &declaration.effects {
            content = content.push(receipt_declared_effect_view(effect));
        }
        if declaration.effects.is_empty() {
            content = content.push(text(fl!("activity-receipt-no-declared-effects")).size(12.0));
        }
    } else if receipt.declaration_error.is_none() {
        content = content.push(text(fl!("activity-receipt-declaration-unavailable")).size(12.0));
    }
    container(content)
        .padding(12)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::tool_card))
        .into()
}

fn receipt_report_view(report: &ActivityReceiptReport) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(8)
        .push(text(receipt_outcome_label(report.outcome)).size(16.0))
        .push(section(fl!("activity-receipt-report-id"), &report.id))
        .push(
            text(fl!(
                "activity-receipt-operation",
                app = report.app_id.clone(),
                operation = report.operation.clone()
            ))
            .size(13.0),
        )
        .push(section(
            fl!("activity-receipt-package-digest"),
            &report.package_digest,
        ));
    if report.outcome == ActivityReceiptOutcome::Indeterminate {
        content = content.push(text(fl!("activity-receipt-indeterminate-hint")).size(12.0));
    }
    if let Some(result) = &report.result {
        let kind = match result.kind {
            ReceiptResultKind::Json => fl!("activity-receipt-result-json"),
            ReceiptResultKind::Text => fl!("activity-receipt-result-text"),
            ReceiptResultKind::Empty => fl!("activity-receipt-result-empty"),
        };
        content = content
            .push(
                text(fl!(
                    "activity-receipt-result-summary",
                    kind = kind,
                    bytes = result.bytes.to_string()
                ))
                .size(13.0),
            )
            .push(section(
                fl!("activity-receipt-result-digest"),
                &result.sha256,
            ))
            .push(text(fl!("activity-receipt-digest-caveat")).size(12.0))
            .push(text(fl!("activity-receipt-preview-hint")).size(12.0))
            .push(text(&result.preview).size(13.0));
        if result.preview_truncated {
            content = content.push(text(fl!("activity-receipt-truncated")).size(12.0));
        }
    } else {
        content = content.push(text(fl!("activity-receipt-no-result")).size(12.0));
    }
    if let Some(error) = &report.error {
        content = content.push(section(fl!("activity-receipt-error"), error));
    }
    content.into()
}

fn receipt_declared_effect_view(effect: &ReceiptDeclaredEffect) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(4)
        .push(
            text(format!(
                "{}: {}",
                effect_kind_label(effect.kind),
                effect.label
            ))
            .size(13.0),
        )
        .push(
            text(fl!(
                "activity-preview-recovery",
                recovery = effect_recovery_label(effect.recovery)
            ))
            .size(12.0),
        );
    if let Some(argument) = &effect.target_arg {
        content = content.push(section(fl!("activity-preview-target-argument"), argument));
    }
    content.into()
}

fn object_operation_text(description: &AppObjectDescription) -> String {
    let invocation = &description.invocation;
    format!(
        "{}\n{}\n{}\n{}",
        fl!(
            "activity-object-operation-app",
            id = invocation.app_id.clone()
        ),
        fl!(
            "activity-object-operation-name",
            operation = invocation.operation.clone()
        ),
        fl!("activity-object-operation-args"),
        serde_json::Value::from(invocation.args.clone()),
    )
}

fn object_field(label: String, value: &str, field: ObjectField) -> Element<'_, AppMessage> {
    Column::new()
        .spacing(4)
        .push(text(label.clone()).size(13.0))
        .push(
            widget::text_input(label, value)
                .on_input(move |value| AppMessage::Activities(Message::ObjectField(field, value))),
        )
        .into()
}

fn panel(body: Element<'_, AppMessage>) -> Element<'_, AppMessage> {
    container(body)
        .padding(20)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::card))
        .into()
}

fn state_badge(state: ActivityState) -> Element<'static, AppMessage> {
    let dark = styles::active().dark;
    let color = match state {
        ActivityState::Active => if dark { 0x60a5fa } else { 0x2563eb },
        ActivityState::Paused => if dark { 0xfbbf24 } else { 0xd97706 },
        ActivityState::Completed => if dark { 0x34d399 } else { 0x059669 },
        ActivityState::Cancelled => 0,
    };
    let color = if color == 0 {
        styles::active().muted_foreground
    } else {
        cosmic::iced::Color::from_rgb8((color >> 16) as u8, (color >> 8 & 0xff) as u8, (color & 0xff) as u8)
    };
    container(colored(state_label(state), 11.0, color).font(medium()).line_height(LineHeight::Absolute(16.0.into())))
        .padding([2, 8])
        .class(theme::Container::custom(styles::pill))
        .into()
}

fn editable(state: ActivityState) -> bool {
    matches!(state, ActivityState::Active | ActivityState::Paused)
}

fn state_label(state: ActivityState) -> String {
    match state {
        ActivityState::Active => fl!("activity-active"),
        ActivityState::Paused => fl!("activity-paused"),
        ActivityState::Completed => fl!("activity-completed"),
        ActivityState::Cancelled => fl!("activity-cancelled"),
    }
}

/// Shows a core job status such as `waiting_approval`.
fn job_status(status: &str) -> String {
    fl!("job-status", status = status)
}

fn field(label: String, value: &str, field: Field) -> Element<'_, AppMessage> {
    Column::new()
        .spacing(4)
        .push(text(label.clone()).size(13.0))
        .push(
            widget::text_input(label, value)
                .on_input(move |value| AppMessage::Activities(Message::Field(field, value))),
        )
        .into()
}

fn section(label: String, value: &str) -> Element<'_, AppMessage> {
    Column::new()
        .spacing(4)
        .push(text(label).size(14.0))
        .push(text(value).size(13.0))
        .into()
}

fn sized(label: String, kind: Btn, message: Message, enabled: bool) -> Element<'static, AppMessage> {
    button::custom(container(text(label).size(14.0).font(medium())).center_y(Length::Fill))
        .height(Length::Fixed(32.0))
        .padding([0, 12])
        .class(styles::btn(kind))
        .on_press_maybe(enabled.then_some(AppMessage::Activities(message)))
        .into()
}

fn control(label: String, message: Message, enabled: bool) -> Element<'static, AppMessage> {
    sized(label, Btn::Outline, message, enabled)
}

fn destructive(label: String, message: Message, enabled: bool) -> Element<'static, AppMessage> {
    sized(label, Btn::Destructive, message, enabled)
}

fn error_card(error: &str) -> Element<'_, AppMessage> {
    container(text(error).size(13.0))
        .padding(12)
        .class(theme::Container::custom(styles::tool_error_card))
        .into()
}

fn attention_view(detail: &ActivityDetailResponse, pending_only: bool) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(8)
        .push(text(fl!("activity-attention")).size(18.0))
        .push(text(fl!("activity-attention-hint")).size(12.0));
    let Some(attention) = &detail.attention else {
        return content
            .push(match &detail.attention_error {
                Some(error) => error_card(error),
                None => text(fl!("activity-attention-unavailable"))
                    .size(12.0)
                    .into(),
            })
            .into();
    };
    let counts = &attention.counts;
    content = content.push(
        text(fl!(
            "activity-attention-counts",
            queued = counts.queued,
            running = counts.running,
            waiting = counts.waiting,
            completed = counts.completed,
            failed = counts.failed,
            cancelled = counts.cancelled,
            indeterminate = counts.indeterminate
        ))
        .size(12.0),
    );
    content = content
        .push(text(fl!("activity-attention-decisions")).size(15.0))
        .push(text(fl!("activity-attention-decisions-hint")).size(11.0));
    let decisions = attention.decisions.iter().filter(|decision| !pending_only
        || matches!(decision.status, ActivityDecisionStatus::Pending | ActivityDecisionStatus::Unavailable));
    if decisions.clone().next().is_none() {
        content = content.push(text(fl!("activity-attention-no-decisions")).size(12.0));
    }
    for decision in decisions.take(if pending_only { 4 } else { usize::MAX }) {
        content = content.push(attention_decision_view(decision));
    }
    content = content.push(text(fl!("activity-attention-issues")).size(15.0));
    if attention.issues.is_empty() {
        content = content.push(text(fl!("activity-attention-no-issues")).size(12.0));
    }
    for issue in attention.issues.iter().take(if pending_only { 4 } else { usize::MAX }) {
        content = content.push(attention_issue_view(issue));
    }
    if pending_only {
        return content.into();
    }
    content = content
        .push(text(fl!("activity-attention-notifications")).size(15.0))
        .push(text(fl!("activity-attention-notifications-hint")).size(11.0));
    if attention.notifications.is_empty() {
        content = content.push(text(fl!("activity-attention-no-notifications")).size(12.0));
    }
    for notification in &attention.notifications {
        content = content.push(attention_notification_view(notification));
    }
    if attention.has_more.decisions || attention.has_more.issues || attention.has_more.notifications
    {
        content = content.push(
            text(fl!(
                "activity-attention-truncated",
                decisions = attention.totals.decisions,
                issues = attention.totals.issues,
                notifications = attention.totals.notifications
            ))
            .size(11.0),
        );
    }
    content.into()
}

fn attention_decision_view(decision: &ActivityAttentionDecision) -> Element<'_, AppMessage> {
    let status = match decision.status {
        ActivityDecisionStatus::Pending => fl!("activity-attention-decision-pending"),
        ActivityDecisionStatus::Approved => fl!("activity-attention-decision-approved"),
        ActivityDecisionStatus::Denied => fl!("activity-attention-decision-denied"),
        ActivityDecisionStatus::Unavailable => fl!("activity-attention-decision-unavailable"),
    };
    let title = decision
        .verb
        .as_deref()
        .unwrap_or_else(|| decision.error.as_deref().unwrap_or(&decision.id));
    let mut content = Column::new()
        .spacing(4)
        .push(text(format!("{status} · {title}")).size(13.0))
        .push(text(format!("{} · {}", decision.job_id, decision.id)).size(11.0));
    if let Some(reason) = &decision.reason {
        content = content.push(text(reason).size(12.0));
    }
    if let Some(session) = &decision.session_id {
        content = content.push(
            button::text(fl!("activity-open-session"))
                .on_press(AppMessage::OpenActivitySession(session.clone())),
        );
    }
    container(content)
        .padding(10)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::tool_card))
        .into()
}

fn attention_issue_view(issue: &ActivityAttentionIssue) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(4)
        .push(text(&issue.title).size(13.0))
        .push(
            text(format!(
                "{} · {} · {}",
                issue.job_id,
                job_status(&issue.status),
                fl!("job-phase", phase = issue.execution_phase.as_str())
            ))
            .size(11.0),
        )
        .push(text(&issue.message).size(12.0));
    if let Some(session) = &issue.session_id {
        content = content.push(
            button::text(fl!("activity-open-session"))
                .on_press(AppMessage::OpenActivitySession(session.clone())),
        );
    }
    container(content)
        .padding(10)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::tool_card))
        .into()
}

fn attention_notification_view(
    notification: &ActivityAttentionNotification,
) -> Element<'_, AppMessage> {
    container(
        Column::new()
            .spacing(4)
            .push(text(&notification.title).size(13.0))
            .push(
                text(format!(
                    "{} · {} · {}",
                    notification.source,
                    match notification.severity {
                        yuos_agent_protocol::ActivityNotificationSeverity::Info => fl!("activity-severity-info"),
                        yuos_agent_protocol::ActivityNotificationSeverity::Warning => fl!("warning"),
                        yuos_agent_protocol::ActivityNotificationSeverity::Error => fl!("activity-severity-error"),
                        yuos_agent_protocol::ActivityNotificationSeverity::Critical => fl!("activity-severity-critical"),
                    },
                    match notification.state {
                        yuos_agent_protocol::ActivityNotificationState::Unread => fl!("activity-notification-unread"),
                        yuos_agent_protocol::ActivityNotificationState::Read => fl!("activity-notification-read"),
                        yuos_agent_protocol::ActivityNotificationState::Acknowledged => fl!("activity-notification-acknowledged"),
                        yuos_agent_protocol::ActivityNotificationState::Dismissed => fl!("activity-notification-dismissed"),
                    }
                ))
                .size(11.0),
            )
            .push(
                text(fl!(
                    "activity-attention-notification-updates",
                    count = notification.occurrences
                ))
                .size(11.0),
            )
            .push(text(&notification.body).size(12.0)),
    )
    .padding(10)
    .width(Length::Fill)
    .class(theme::Container::custom(styles::tool_card))
    .into()
}

fn job_view(job: &ActivityJobView, available: bool, can_retry: bool) -> Element<'_, AppMessage> {
    let mut content = Column::new()
        .spacing(6)
        .push(
            text(if job.title.is_empty() {
                &job.id
            } else {
                &job.title
            })
            .size(15.0),
        )
        .push(
            text(format!(
                "{} · {} · {}",
                job.id,
                job_status(&job.status),
                job.created_at
            ))
            .size(12.0),
        );
    if let Some(finished) = &job.finished_at {
        content =
            content.push(text(fl!("activity-job-finished", time = finished.clone())).size(11.0));
    }
    if let Some(response) = &job.response {
        content = content.push(text(response).size(13.0));
    }
    if let Some(error) = &job.error {
        content = content.push(error_card(error));
    }
    for waiting in &job.waiting_on {
        content =
            content.push(text(fl!("activity-waiting-on", reason = waiting.clone())).size(12.0));
    }
    let mut controls = Row::new().spacing(8);
    if let Some(session) = &job.session_id {
        controls = controls.push(
            button::text(fl!("activity-open-session"))
                .on_press(AppMessage::OpenActivitySession(session.clone())),
        );
    }
    if job.finished_at.is_none() && !matches!(job.status.as_str(), "ok" | "error" | "cancelled") {
        controls = controls.push(destructive(
            fl!("activity-stop-job"),
            Message::CancelJob(job.id.clone()),
            available,
        ));
    }
    if matches!(job.status.as_str(), "error" | "cancelled") {
        controls = controls.push(control(
            fl!("activity-retry-job"),
            Message::RetryJob(job.id.clone()),
            available && can_retry,
        ));
    }
    container(content.push(controls))
        .padding(12)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::tool_card))
        .into()
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/activities.rs"
    ));
}
