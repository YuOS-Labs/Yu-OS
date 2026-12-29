use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cosmic::widget;

use crate::bridge::{
    ConversationJob, HistoryMessage, HistoryResponse, SessionSummary,
    ToolCallView, ToolPhase, ToolResultView, Usage,
};
use crate::fl;

const MAX_BRANCH_CONTEXT_CHARS: usize = 32 * 1024;
const MAX_BRANCH_MESSAGE_CHARS: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChatRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TokenUsage {
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) cache_read_tokens: u64,
    pub(crate) cache_write_tokens: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum MessageSegment {
    Prose(Vec<widget::markdown::Item>),
    Code { lang: String, code: String },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ChatMessage {
    pub(crate) role: Option<ChatRole>,
    pub(crate) content: String,
    pub(crate) tool_calls: Vec<ToolCallView>,
    pub(crate) tool_results: Vec<ToolResultView>,
    pub(crate) reasoning: Vec<String>,
    pub(crate) usage: Option<TokenUsage>,
    pub(crate) task_id: Option<String>,
    /// Heard part of an interrupted voice reply; replaces `content` in model context.
    pub(crate) spoken: Option<String>,
    pub(crate) attachments: Vec<yuos_agent_protocol::AttachmentMetadata>,
    pub(crate) memory_sources: Vec<yuos_agent_protocol::MemoryAccess>,
    pub(crate) warnings: Vec<String>,
    pub(crate) error: Option<String>,
    pub(crate) parsed_markdown: Option<Vec<widget::markdown::Item>>,
    pub(crate) segments: Vec<MessageSegment>,
    pub(crate) in_progress: bool,
    pub(crate) details_open: bool,
    pub(crate) tools_open: bool,
    pub(crate) expanded_tool_groups: std::collections::BTreeSet<String>,
    /// Counted by the broker as a user turn, so rewind and fork can address it.
    pub(crate) prompt: bool,
    interrupted: bool,
}

/// User turns from `start` to the end, as the broker counts them for revert.
pub(crate) fn user_turns_from(messages: &[ChatMessage], start: usize) -> u32 {
    messages
        .get(start..)
        .map_or(0, |rest| rest.iter().filter(|message| message.prompt).count() as u32)
}

impl ChatMessage {
    pub(crate) fn user(content: String) -> Self {
        Self {
            role: Some(ChatRole::User),
            content,
            prompt: true,
            ..Self::default()
        }
    }

    pub(crate) fn assistant_streaming() -> Self {
        Self {
            role: Some(ChatRole::Assistant),
            in_progress: true,
            ..Self::default()
        }
    }

    pub(crate) fn role(&self) -> ChatRole {
        self.role.clone().unwrap_or(ChatRole::Assistant)
    }

    pub(crate) fn refresh_markdown(&mut self) {
        if self.content.trim().is_empty() {
            self.parsed_markdown = None;
            self.segments.clear();
        } else {
            let items = widget::markdown::parse(&self.content).collect::<Vec<_>>();
            self.parsed_markdown = (!items.is_empty()).then_some(items);
            self.segments = parse_message_segments(&self.content);
        }
    }

    pub(crate) fn is_visibly_empty(&self) -> bool {
        self.content.trim().is_empty()
            && self.tool_calls.is_empty()
            && self.tool_results.is_empty()
            && self.reasoning.is_empty()
            && self.usage.is_none()
            && self.attachments.is_empty()
            && self.memory_sources.is_empty()
            && self.warnings.is_empty()
            && self.error.is_none()
    }

    pub(crate) fn upsert_tool_call(&mut self, mut call: ToolCallView) {
        if !call.id.is_empty()
            && let Some(existing) = self
                .tool_calls
                .iter_mut()
                .find(|existing| existing.id == call.id)
        {
            if call.input.is_null() {
                call.input = std::mem::take(&mut existing.input);
            }
            *existing = call;
        } else {
            self.tool_calls.push(call);
        }
    }

    pub(crate) fn upsert_tool_result(&mut self, result: ToolResultView) {
        if !result.id.is_empty()
            && let Some(existing) = self
                .tool_results
                .iter_mut()
                .find(|existing| existing.id == result.id)
        {
            *existing = result;
        } else {
            self.tool_results.push(result);
        }
    }

    pub(crate) fn append_reasoning(&mut self, summaries: Vec<String>) {
        for summary in summaries {
            let summary = summary.trim();
            if !summary.is_empty() && !self.reasoning.iter().any(|existing| existing == summary) {
                self.reasoning.push(summary.to_string());
            }
        }
    }

    pub(crate) fn accumulate_usage(&mut self, turn: &Usage) {
        let usage = self.usage.get_or_insert_with(TokenUsage::default);
        usage.input_tokens = usage
            .input_tokens
            .saturating_add(u64::from(turn.input_tokens));
        usage.output_tokens = usage
            .output_tokens
            .saturating_add(u64::from(turn.output_tokens));
        usage.cache_read_tokens = usage
            .cache_read_tokens
            .saturating_add(u64::from(turn.cache_read_tokens));
        usage.cache_write_tokens = usage
            .cache_write_tokens
            .saturating_add(u64::from(turn.cache_write_tokens));
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum HistoryState {
    #[default]
    NotLoaded,
    Loading,
    Loaded,
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct LocalSession {
    pub(crate) title: String,
    started_at: Instant,
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) remote_id: Option<String>,
    pub(crate) parent_id: Option<String>,
    pub(crate) agent_path: Option<String>,
    pub(crate) workspace_id:Option<String>,
    pub(crate) provisional_remote_id: Option<String>,
    pub(crate) persistent_context: Option<String>,
    pub(crate) history: HistoryState,
    pub(crate) last_ts_ms: Option<i64>,
    pub(crate) message_count: i64,
    pub(crate) archived: bool,
    pub(crate) manageable: bool,
    pub(crate) legacy: bool,
    pub(crate) running: bool,
    /// An external agent waits for a permission decision.
    pub(crate) waiting: bool,
    pub(crate) temporary: bool,
    pub(crate) external: Option<crate::external::ExternalState>,
}

impl LocalSession {
    fn new() -> Self {
        Self {
            title: String::new(),
            started_at: Instant::now(),
            messages: Vec::new(),
            remote_id: None,
            parent_id: None,
            agent_path: None,
            workspace_id:None,
            provisional_remote_id: None,
            persistent_context: None,
            history: HistoryState::Loaded,
            last_ts_ms: None,
            message_count: 0,
            archived: false,
            manageable: true,
            legacy: false,
            running: false,
            waiting: false,
            temporary: false,
            external: None,
        }
    }

    fn new_temporary() -> Self {
        Self {
            temporary: true,
            manageable: false,
            ..Self::new()
        }
    }

    fn from_external(session: &yuos_agent_protocol::ExternalSession) -> Self {
        Self {
            title: session.title.clone(),
            parent_id: session.parent_id.clone(),
            last_ts_ms: Some(session.updated_ms),
            archived: session.archived,
            running: session.running,
            waiting: session.waiting,
            external: Some(crate::external::ExternalState::from_session(session)),
            ..Self::new()
        }
    }

    pub(crate) fn external_id(&self) -> Option<&str> {
        self.external.as_ref().map(|external| external.id.as_str())
    }

    fn from_summary(summary: &SessionSummary) -> Self {
        Self {
            title: summary.title.clone(),
            started_at: Instant::now(),
            messages: Vec::new(),
            remote_id: Some(summary.id.clone()),
            parent_id: summary.parent_id.clone(),
            agent_path: summary.agent_path.clone(),
            workspace_id:summary.workspace_id.clone(),
            provisional_remote_id: None,
            persistent_context: None,
            history: HistoryState::NotLoaded,
            last_ts_ms: summary.last_ts_ms,
            message_count: summary.message_count,
            archived: summary.archived,
            manageable: summary.manageable,
            legacy: summary.legacy,
            running: summary.running,
            waiting: false,
            temporary: false,
            external: None,
        }
    }

    pub(crate) fn display_title(&self) -> String {
        if self.title.trim().is_empty() {
            fl!("new-session")
        } else {
            self.title.clone()
        }
    }

    pub(crate) fn relative_label(&self) -> String {
        if let Some(timestamp) = self.last_ts_ms {
            return relative_time_label(timestamp, now_ms());
        }
        let seconds = self.started_at.elapsed().as_secs();
        if seconds < 60 {
            fl!("just-now")
        } else if seconds < 3_600 {
            fl!("minutes-ago", count = (seconds / 60))
        } else if seconds < 86_400 {
            fl!("hours-ago", count = (seconds / 3_600))
        } else {
            fl!("days-ago", count = (seconds / 86_400))
        }
    }
}

#[derive(Debug)]
pub(crate) struct SessionState {
    sessions: Vec<LocalSession>,
    active: usize,
    error: Option<String>,
}

pub(crate) struct ReattachTask {
    pub(crate) session_index: usize,
    pub(crate) id: String,
    pub(crate) queued_after: usize,
    pub(crate) tail_id: String,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            sessions: vec![LocalSession::new()],
            active: 0,
            error: None,
        }
    }
}

impl SessionState {
    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    pub(crate) fn active(&self) -> Option<&LocalSession> {
        self.sessions.get(self.active)
    }

    pub(crate) fn active_mut(&mut self) -> Option<&mut LocalSession> {
        self.sessions.get_mut(self.active)
    }

    pub(crate) fn get(&self, index: usize) -> Option<&LocalSession> {
        self.sessions.get(index)
    }

    pub(crate) fn get_mut(&mut self, index: usize) -> Option<&mut LocalSession> {
        self.sessions.get_mut(index)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &LocalSession> {
        self.sessions.iter()
    }

    pub(crate) fn agent_path(&self, id: &str) -> Option<String> {
        let session = self
            .sessions
            .iter()
            .find(|session| session.remote_id.as_deref() == Some(id))?;
        session
            .agent_path
            .clone()
            .or_else(|| session.parent_id.is_none().then(|| "/root".to_string()))
    }

    pub(crate) fn resolve_agent_path(&self, reference: &str) -> Option<String> {
        if reference.starts_with('/') {
            return Some(reference.to_string());
        }
        let current = self.active()?.remote_id.as_deref()?;
        Some(format!("{}/{}", self.agent_path(current)?, reference))
    }

    pub(crate) fn agent_session_id(&self, path: &str) -> Option<String> {
        fn root_id(sessions: &SessionState, id: &str, depth: usize) -> Option<String> {
            if depth > 3 {
                return None;
            }
            let session = sessions
                .sessions
                .iter()
                .find(|session| session.remote_id.as_deref() == Some(id))?;
            match session.parent_id.as_deref() {
                Some(parent) => root_id(sessions, parent, depth + 1),
                None => Some(id.to_string()),
            }
        }

        let active_id = self.active()?.remote_id.as_deref()?;
        let active_root = root_id(self, active_id, 0)?;
        self.sessions.iter().find_map(|session| {
            let id = session.remote_id.as_ref()?;
            (root_id(self, id, 0).as_deref() == Some(active_root.as_str())
                && self.agent_path(id).as_deref() == Some(path))
            .then(|| id.clone())
        })
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub(crate) fn select(&mut self, index: usize) -> bool {
        if index >= self.sessions.len() {
            return false;
        }
        self.active = index;
        true
    }

    pub(crate) fn new_session(&mut self) {
        self.sessions.push(LocalSession::new());
        self.active = self.sessions.len() - 1;
    }

    /// Merge the bridge's external agent sessions; returns the index of `select`.
    pub(crate) fn merge_external(
        &mut self,
        sessions: Vec<yuos_agent_protocol::ExternalSession>,
        select: Option<&str>,
    ) -> Option<usize> {
        let ids: std::collections::HashSet<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
        let active_id = self.active().and_then(|session| session.external_id()).map(str::to_owned);
        for session in &mut self.sessions {
            if session.external_id().is_some_and(|id| !ids.contains(id)) {
                session.archived = true;
            }
        }
        for remote in &sessions {
            match self.sessions.iter_mut().find(|session| session.external_id() == Some(remote.id.as_str())) {
                Some(existing) => {
                    existing.title = remote.title.clone();
                    existing.parent_id = remote.parent_id.clone();
                    existing.archived = remote.archived;
                    existing.last_ts_ms = Some(remote.updated_ms);
                    existing.waiting = remote.waiting;
                    if active_id.as_deref() != Some(remote.id.as_str()) {
                        existing.running = remote.running;
                    }
                }
                None => self.sessions.push(LocalSession::from_external(remote)),
            }
        }
        let index = select.and_then(|id| self.sessions.iter().position(|session| session.external_id() == Some(id)));
        if let Some(index) = index {
            self.active = index;
        }
        index
    }

    pub(crate) fn apply_external(&mut self, id: &str, event: yuos_agent_protocol::ExternalEvent) -> bool {
        let Some(session) = self.sessions.iter_mut().find(|session| session.external_id() == Some(id)) else {
            return false;
        };
        crate::external::apply(session, event);
        true
    }

    pub(crate) fn external_mut(&mut self, id: &str) -> Option<&mut crate::external::ExternalState> {
        self.sessions.iter_mut().filter_map(|session| session.external.as_mut()).find(|external| external.id == id)
    }

    pub(crate) fn is_active_temporary(&self) -> bool {
        self.active().is_some_and(|session| session.temporary)
    }

    pub(crate) fn new_temporary_session(&mut self) {
        self.discard_temporary();
        self.sessions.push(LocalSession::new_temporary());
        self.active = self.sessions.len() - 1;
    }

    /// Removes all temporary sessions from memory, keeping `self.active` valid
    /// and ensuring at least one non-temporary session exists.
    pub(crate) fn discard_temporary(&mut self) {
        let mut removed_before_active = 0usize;
        let active_was_temp = self.is_active_temporary();
        let old_active = self.active;
        let mut idx = 0usize;
        self.sessions.retain(|session| {
            let keep = !session.temporary;
            if !keep && idx < old_active {
                removed_before_active += 1;
            }
            idx += 1;
            keep
        });
        if self.sessions.is_empty() {
            self.sessions.push(LocalSession::new());
            self.active = 0;
        } else if active_was_temp {
            // Land on a fresh empty non-temporary chat if one exists, otherwise create one.
            if let Some(empty_idx) = self
                .sessions
                .iter()
                .rposition(|s| s.remote_id.is_none() && s.messages.is_empty() && !s.archived)
            {
                self.active = empty_idx;
            } else {
                self.sessions.push(LocalSession::new());
                self.active = self.sessions.len() - 1;
            }
        } else {
            self.active = old_active
                .saturating_sub(removed_before_active)
                .min(self.sessions.len() - 1);
        }
    }

    /// Discards temporary sessions while remapping a target non-temporary index.
    pub(crate) fn discard_temporary_and_remap(&mut self, target_index: usize) -> Option<usize> {
        if target_index >= self.sessions.len() || self.sessions[target_index].temporary {
            return None;
        }
        let removed_before = self.sessions[..target_index]
            .iter()
            .filter(|s| s.temporary)
            .count();
        self.sessions.retain(|s| !s.temporary);
        let mapped = target_index.saturating_sub(removed_before);
        (mapped < self.sessions.len()).then_some(mapped)
    }

    pub(crate) fn retry_session(
        &mut self,
        prefix: Vec<ChatMessage>,
        context: String,
        title: String,
    ) {
        let mut session = LocalSession::new();
        session.workspace_id=self.active().and_then(|source|source.workspace_id.clone());
        session.title = fl!("retry-title", title = title);
        session.messages = prefix;
        session.message_count = session.messages.len() as i64;
        session.persistent_context = (!context.is_empty()).then_some(context);
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
    }

    pub(crate) fn merge_remote(&mut self, summaries: Vec<SessionSummary>) -> bool {
        let mut active_updated = false;
        for summary in summaries {
            if let Some((index, existing)) = self.sessions.iter_mut().enumerate().find(|(_, session)| {
                session.remote_id.as_deref() == Some(summary.id.as_str())
                    || session.provisional_remote_id.as_deref() == Some(summary.id.as_str())
            }) {
                if !summary.title.trim().is_empty() {
                    existing.title = summary.title;
                }
                // The open reply updates its own chat.
                let live = index == self.active
                    && existing.messages.last().is_some_and(|message| message.in_progress);
                let newer = !live
                    && (summary.last_ts_ms > existing.last_ts_ms
                        || summary.message_count > existing.message_count);
                existing.last_ts_ms = match (existing.last_ts_ms, summary.last_ts_ms) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                existing.message_count = existing.message_count.max(summary.message_count);
                existing.archived = summary.archived;
                existing.running = summary.running && !live;
                existing.manageable = summary.manageable;
                existing.legacy = summary.legacy;
                existing.workspace_id = summary.workspace_id;
                existing.parent_id = summary.parent_id;
                existing.agent_path = summary.agent_path;
                if newer && matches!(existing.history, HistoryState::Loaded) {
                    existing.history = HistoryState::NotLoaded;
                    if index == self.active {
                        active_updated = true;
                    }
                }
                continue;
            }

            self.sessions.push(LocalSession::from_summary(&summary));
        }
        active_updated
    }

    pub(crate) fn sync_active_remote(&mut self, summaries: Vec<SessionSummary>) -> bool {
        let incoming_ids: std::collections::HashSet<String> =
            summaries.iter().map(|s| s.id.clone()).collect();
        let active_updated = self.merge_remote(summaries);
        for (index, session) in self.sessions.iter_mut().enumerate() {
            if let Some(id) = session.remote_id.as_deref()
                && !session.archived
                && !session.temporary
                && !session.running
                && index != self.active
                && !incoming_ids.contains(id)
            {
                session.archived = true;
            }
        }
        active_updated
    }

    pub(crate) fn apply_remote_summary(&mut self, summary: SessionSummary, select: bool) -> usize {
        let index = self
            .sessions
            .iter()
            .position(|session| {
                session.remote_id.as_deref() == Some(summary.id.as_str())
                    || session.provisional_remote_id.as_deref() == Some(summary.id.as_str())
            })
            .unwrap_or_else(|| {
                self.sessions.push(LocalSession::from_summary(&summary));
                self.sessions.len() - 1
            });
        let session = &mut self.sessions[index];
        session.remote_id = Some(summary.id);
        session.provisional_remote_id = None;
        session.title = summary.title;
        session.last_ts_ms = summary.last_ts_ms;
        session.message_count = summary.message_count;
        session.archived = summary.archived;
        session.manageable = summary.manageable;
        session.legacy = summary.legacy;
        session.workspace_id=summary.workspace_id;
        session.parent_id = summary.parent_id;
        session.agent_path = summary.agent_path;
        if select {
            self.active = index;
        }
        index
    }

    pub(crate) fn apply_history(
        &mut self,
        session_id: &str,
        result: Result<HistoryResponse, String>,
    ) -> Option<ReattachTask> {
        let Some(session_index) = self
            .sessions
            .iter()
            .position(|session| session.remote_id.as_deref() == Some(session_id))
        else {
            return None;
        };
        let session = &mut self.sessions[session_index];
        match result {
            Ok(response) => {
                session.workspace_id=response.workspace_id.clone();
                session.running = false;
                let active = response
                    .jobs
                    .iter()
                    .filter(Self::active_job)
                    .cloned()
                    .collect::<Vec<_>>();
                if !active.is_empty()
                    && (!response.task_bindings_complete || response.jobs_truncated)
                {
                    session.history = HistoryState::Failed(
                        response
                            .task_bindings_error
                            .unwrap_or_else(|| fl!("history-active-incomplete")),
                    );
                    return None;
                }
                let current = active.first().cloned();
                let prompt_retained = current.as_ref().is_some_and(|task| {
                    response.messages.iter().any(|message| {
                        message.task_id.as_deref() == Some(task.id.as_str())
                            && message.is_user_prompt == Some(true)
                    })
                });
                let rows = response
                    .messages
                    .into_iter()
                    .filter(|row| {
                        current.as_ref().is_none_or(|task| {
                            row.task_id.as_deref() != Some(task.id.as_str())
                                || row.is_user_prompt == Some(true)
                        })
                    })
                    .collect::<Vec<_>>();
                let mut messages: Vec<_> = rows
                    .into_iter()
                    .filter(|row| row.role != "system")
                    .map(Self::history_message)
                    .collect();
                Self::attach_results(&mut messages);
                if response.task_bindings_complete {
                    Self::restore_task_presentations(
                        &mut messages,
                        &response.jobs,
                        current.as_ref().map(|task| task.id.as_str()),
                    );
                }
                for reply in session.messages.drain(..).filter(|reply| reply.interrupted) {
                    let Some(id) = reply.task_id.clone() else {
                        continue;
                    };
                    if !response.task_bindings_complete
                        || !response.jobs.iter().any(|job| job.id == id && job.status == "cancelled")
                    {
                        continue;
                    }
                    let Some(anchor) = messages.iter().rposition(|message| {
                        message.task_id.as_deref() == Some(id.as_str())
                    }) else {
                        continue;
                    };
                    messages.insert(anchor + 1, reply);
                    for index in (0..=anchor).rev() {
                        if messages[index].role() == ChatRole::Assistant
                            && messages[index].task_id.as_deref() == Some(id.as_str())
                        {
                            messages.remove(index);
                        }
                    }
                }
                messages.retain(|message| !message.is_visibly_empty());
                session.messages = messages;
                if let Some(error) = response.presentation_error
                    && let Some(message) = session.messages.last_mut()
                {
                    message.warnings.push(error);
                }
                if let Some(task) = current {
                    if !prompt_retained {
                        let mut user = ChatMessage::user(task.prompt.clone());
                        user.task_id = Some(task.id.clone());
                        if let Some(presentation) = &task.presentation {
                            user.attachments = presentation.attachments.clone();
                        }
                        session.messages.push(user);
                    }
                    let mut assistant = ChatMessage::assistant_streaming();
                    assistant.task_id = Some(task.id.clone());
                    session.messages.push(assistant);
                    session.message_count = session.messages.len() as i64;
                    session.history = HistoryState::Loaded;
                    return Some(ReattachTask {
                        session_index,
                        id: task.id,
                        queued_after: active.len().saturating_sub(1),
                        tail_id: active.last().map(|job| job.id.clone()).unwrap_or_default(),
                    });
                }
                session.message_count = session.messages.len() as i64;
                session.history = HistoryState::Loaded;
            }
            Err(error) => session.history = HistoryState::Failed(error),
        }
        None
    }

    fn active_job(job: &&ConversationJob) -> bool {
        matches!(
            job.status.as_str(),
            "pending" | "running" | "waiting_approval"
        )
    }

    fn history_message(row: HistoryMessage) -> ChatMessage {
        if row.text.starts_with("[Agent mailbox delivery]\n") {
            return ChatMessage::default();
        }
        let role = if row.role == "assistant" {
            ChatRole::Assistant
        } else {
            ChatRole::User
        };
        let (content, inline_reasoning) = if role == ChatRole::Assistant {
            strip_inline_thoughts(&row.text)
        } else {
            (row.text, Vec::new())
        };
        let mut message = ChatMessage {
            role: Some(role.clone()),
            content,
            tool_calls: row.tool_calls,
            tool_results: row.tool_results,
            task_id: row.task_id,
            prompt: row.is_user_prompt == Some(true),
            ..ChatMessage::default()
        };
        if role == ChatRole::Assistant {
            if !inline_reasoning.is_empty() {
                message.append_reasoning(inline_reasoning);
            }
            message.refresh_markdown();
        }
        message
    }

    /// A stored tool result has no name of its own. It follows its call, in the same order
    /// when there are several, so each is shown with the call it answers.
    fn attach_results(messages: &mut [ChatMessage]) {
        let (mut asked, mut answered) = (0, 0);
        for index in 0..messages.len() {
            for mut result in std::mem::take(&mut messages[index].tool_results) {
                let Some(call) = messages[asked].tool_calls.get_mut(answered) else {
                    continue;
                };
                call.id = format!("{asked}-{answered}");
                result.id.clone_from(&call.id);
                result.name.clone_from(&call.name);
                messages[asked].tool_results.push(result);
                answered += 1;
            }
            if !messages[index].tool_calls.is_empty() {
                (asked, answered) = (index, 0);
            }
        }
    }

    fn restore_task_presentations(
        messages: &mut Vec<ChatMessage>,
        jobs: &[ConversationJob],
        replaying: Option<&str>,
    ) {
        for job in jobs {
            if replaying == Some(job.id.as_str()) {
                continue;
            }
            if let Some(presentation) = &job.presentation
                && let Some(user) = messages.iter_mut().find(|message| {
                    message.task_id.as_deref() == Some(job.id.as_str())
                        && message.role() == ChatRole::User
                })
            {
                user.attachments = presentation.attachments.clone();
            }
            let job_error = job
                .error
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| (job.status == "error").then(|| fl!("agent-task-failed")));
            let index = match messages.iter().rposition(|message| {
                message.task_id.as_deref() == Some(job.id.as_str())
                    && message.role() == ChatRole::Assistant
            }) {
                Some(idx) => idx,
                None => {
                    let Some(err) = job_error.clone() else {
                        continue;
                    };
                    let mut assistant = ChatMessage {
                        role: Some(ChatRole::Assistant),
                        task_id: Some(job.id.clone()),
                        error: Some(err),
                        ..ChatMessage::default()
                    };
                    assistant.in_progress = false;
                    if let Some(user_pos) = messages.iter().rposition(|message| {
                        message.task_id.as_deref() == Some(job.id.as_str())
                            && message.role() == ChatRole::User
                    }) {
                        messages.insert(user_pos + 1, assistant);
                        user_pos + 1
                    } else {
                        messages.push(assistant);
                        messages.len() - 1
                    }
                }
            };
            if let Some(err) = job_error
                && messages[index].error.is_none()
            {
                messages[index].error = Some(err);
            }
            let Some(presentation) = &job.presentation else {
                continue;
            };
            if let Some(diagnostic) = &presentation.diagnostic {
                messages[index].warnings.push(diagnostic.clone());
            }
            messages[index].memory_sources = presentation.memory_sources.clone();
            if !presentation.available {
                if presentation.diagnostic.is_none() {
                    messages[index]
                        .warnings
                        .push(fl!("history-details-missing"));
                }
                continue;
            }
            let mut saved_inputs: std::collections::HashMap<String, std::collections::VecDeque<serde_json::Value>> =
                std::collections::HashMap::new();
            let mut latest_intermediate_text: Option<String> = None;
            for (pos, message) in messages.iter_mut().enumerate() {
                if message.task_id.as_deref() != Some(job.id.as_str()) {
                    continue;
                }
                for call in message.tool_calls.drain(..) {
                    if !call.name.is_empty() && !call.input.is_null() {
                        saved_inputs
                            .entry(call.name)
                            .or_default()
                            .push_back(call.input);
                    }
                }
                message.tool_results.clear();
                // Collapse earlier intermediate pre-tool status narration for
                // the same task so history renders one clean assistant bubble.
                if pos != index && message.role() == ChatRole::Assistant {
                    if !message.content.trim().is_empty() {
                        latest_intermediate_text = Some(message.content.clone());
                    }
                    message.content.clear();
                    message.parsed_markdown = None;
                    message.segments.clear();
                }
            }
            let message = &mut messages[index];
            if message.content.trim().is_empty()
                && let Some(fallback) = latest_intermediate_text
            {
                message.content = fallback;
                message.refresh_markdown();
            }
            message.append_reasoning(presentation.reasoning.clone());
            message.usage = presentation.usage.as_ref().map(|usage| TokenUsage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_write_tokens: usage.cache_write_tokens,
            });
            for tool in &presentation.tools {
                let input = saved_inputs
                    .get_mut(&tool.name)
                    .and_then(|q| q.pop_front())
                    .unwrap_or(serde_json::Value::Null);
                message.upsert_tool_call(ToolCallView {
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                    input,
                    partial_json: String::new(),
                    in_progress: false,
                    phase: Some(match tool.ok {
                        Some(true) => ToolPhase::Completed,
                        Some(false) => ToolPhase::Failed,
                        None => ToolPhase::Unconfirmed,
                    }),
                });
                if let Some(ok) = tool.ok {
                    message.upsert_tool_result(ToolResultView {
                        id: tool.id.clone(),
                        name: tool.name.clone(),
                        is_error: !ok,
                        latency_ms: tool.latency_ms,
                        bytes_returned: tool.bytes_returned,
                        error_preview: tool.error_preview.clone(),
                        ..ToolResultView::default()
                    });
                }
            }
        }
    }

    pub(crate) fn history_ready(&self) -> bool {
        self.active().is_none_or(|session| {
            session.remote_id.is_none() || matches!(session.history, HistoryState::Loaded)
        })
    }

    pub(crate) fn invalidate_history(&mut self, index: usize) {
        if let Some(session) = self.sessions.get_mut(index)
            && session.remote_id.is_some()
        {
            session.history = HistoryState::NotLoaded;
        }
    }

    /// The chat's reply goes on in the background; opening it follows it again.
    pub(crate) fn keep_running(&mut self, index: usize) {
        if let Some(session) = self.sessions.get_mut(index) {
            session.remote_id = session.remote_id.take().or(session.provisional_remote_id.take());
            session.persistent_context = None;
            session.running = true;
            session.history = HistoryState::NotLoaded;
        }
    }

    pub(crate) fn begin_history_load(
        &mut self,
        index: usize,
        bridge_available: bool,
        offline_error: String,
    ) -> Option<String> {
        let session = self.sessions.get_mut(index)?;
        if !matches!(
            session.history,
            HistoryState::NotLoaded | HistoryState::Failed(_)
        ) {
            return None;
        }
        let Some(remote_id) = session.remote_id.clone() else {
            session.history = HistoryState::Loaded;
            return None;
        };
        if !bridge_available {
            session.history = HistoryState::Failed(offline_error);
            return None;
        }
        session.history = HistoryState::Loading;
        Some(remote_id)
    }

    pub(crate) fn reconcile_provisional(
        &mut self,
        session_index: usize,
        session_id: &str,
        result: &Result<bool, String>,
    ) {
        let Some(session) = self.sessions.get_mut(session_index) else {
            return;
        };
        if session.provisional_remote_id.as_deref() != Some(session_id) {
            return;
        }
        match result {
            Ok(true) => {
                session.remote_id = Some(session_id.to_string());
                session.provisional_remote_id = None;
                session.history = HistoryState::Loaded;
            }
            Ok(false) => {
                session.provisional_remote_id = None;
                if session.persistent_context.is_none() {
                    session.persistent_context = build_branch_context(&session.messages);
                }
            }
            Err(_) => {}
        }
    }

    pub(crate) fn begin_stream(&mut self, prompt: String) -> StreamSession {
        let index = self.active;
        let session = self
            .active_mut()
            .expect("session state always contains an active session");
        let temporary = session.temporary;
        if session.title.trim().is_empty() {
            session.title = title_from_prompt(&prompt);
        }
        session.last_ts_ms = Some(now_ms());
        let (remote_id, persistent_context) = if temporary {
            // Temporary chats stay strictly RAM-only: never bind a saved session,
            // and carry prior turns of this temporary chat in `branch_context`.
            (None, temporary_history(&session.messages))
        } else {
            let remote_id = session
                .remote_id
                .clone()
                .or_else(|| session.provisional_remote_id.clone());
            let persistent_context = session
                .persistent_context
                .as_deref()
                .map(str::trim)
                .filter(|context| !context.is_empty())
                .map(ToOwned::to_owned);
            (remote_id, persistent_context)
        };
        session.messages.push(ChatMessage::user(prompt));
        session.messages.push(ChatMessage::assistant_streaming());
        session.message_count = session.messages.len() as i64;
        StreamSession {
            index,
            remote_id,
            persistent_context,
            temporary,
        }
    }

    /// Shows what the user said during a reply; the reply stays last.
    pub(crate) fn add_said(&mut self, index: usize, text: String) {
        if let Some(session) = self.sessions.get_mut(index) {
            let reply = session.messages.len().saturating_sub(1);
            session.messages.insert(reply, ChatMessage::user(text));
            session.message_count = session.messages.len() as i64;
        }
    }

    pub(crate) fn mark_spoken(&mut self, task_id: &str, spoken: String) {
        if let Some(message) = self
            .sessions
            .iter_mut()
            .flat_map(|session| session.messages.iter_mut())
            .find(|message| {
                message.role() == ChatRole::Assistant && message.task_id.as_deref() == Some(task_id)
            })
        {
            message.spoken = Some(spoken);
        }
    }

    /// The active conversation's interrupted voice reply, for the next turn.
    pub(crate) fn pending_spoken_reply(&self) -> Option<yuos_agent_protocol::SpokenReply> {
        let session = self.active()?;
        if session.temporary {
            return None;
        }
        let message = session.messages.last()?;
        Some(yuos_agent_protocol::SpokenReply {
            task_id: message.task_id.clone()?,
            text: message.spoken.clone()?,
        })
    }

    pub(crate) fn streaming_assistant_mut(
        &mut self,
        session_index: usize,
    ) -> Option<&mut ChatMessage> {
        let message = self.sessions.get_mut(session_index)?.messages.last_mut()?;
        (message.role() == ChatRole::Assistant).then_some(message)
    }

    pub(crate) fn capture_remote(&mut self, session_index: usize, id: Option<&str>) {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(session_index) else {
            return;
        };
        if session.temporary {
            return;
        }
        session.remote_id = Some(id.to_string());
        session.provisional_remote_id = None;
        session.persistent_context = None;
        session.history = HistoryState::Loaded;
    }

    pub(crate) fn capture_provisional(&mut self, session_index: usize, id: Option<&str>) {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return;
        };
        if let Some(session) = self.sessions.get_mut(session_index)
            && !session.temporary
            && session.remote_id.is_none()
        {
            session.provisional_remote_id = Some(id.to_string());
        }
    }

    pub(crate) fn finalize_stream(
        &mut self,
        session_index: usize,
        fallback: Option<String>,
        interrupted: bool,
    ) {
        let Some(session) = self.sessions.get_mut(session_index) else {
            return;
        };
        let Some(message) = session.messages.last_mut() else {
            return;
        };
        if message.role() != ChatRole::Assistant {
            return;
        }
        let clean_fallback = fallback.filter(|answer| !answer.trim().is_empty());
        if !interrupted && let Some(answer) = clean_fallback {
            message.content = answer;
        } else if message.content.trim().is_empty() {
            if let Some(answer) = clean_fallback {
                message.content = answer;
            } else if interrupted {
                message.content = fl!("interrupted");
            }
        }
        if interrupted
            && !message.content.trim().is_empty()
            && message.content != fl!("interrupted")
            && !message.warnings.contains(&fl!("interrupted"))
        {
            message.warnings.push(fl!("interrupted"));
        }
        message.in_progress = false;
        message.interrupted = interrupted;
        for call in &mut message.tool_calls {
            if !message
                .tool_results
                .iter()
                .any(|result| !call.id.is_empty() && result.id == call.id)
            {
                call.in_progress = false;
                call.phase = Some(ToolPhase::Unconfirmed);
            }
        }
        message.refresh_markdown();
        if message.is_visibly_empty() {
            session.messages.pop();
        }
        session.message_count = session.messages.len() as i64;
        session.last_ts_ms = Some(now_ms());
    }

    pub(crate) fn retry_branch(
        &self,
        assistant_index: usize,
    ) -> Option<(Vec<ChatMessage>, String, String, String)> {
        let session = self.active()?;
        let user_index = session
            .messages
            .get(..assistant_index)
            .unwrap_or(&session.messages)
            .iter()
            .rposition(|message| {
                message.role() == ChatRole::User && !message.content.trim().is_empty()
            })?;
        let prompt = session.messages[user_index].content.clone();
        let prefix = session.messages[..user_index].to_vec();
        let context = build_branch_context(&prefix).unwrap_or_default();
        Some((prefix, prompt, context, session.display_title()))
    }
}

pub(crate) struct StreamSession {
    pub(crate) index: usize,
    pub(crate) remote_id: Option<String>,
    pub(crate) persistent_context: Option<String>,
    pub(crate) temporary: bool,
}

pub(crate) fn build_branch_context(messages: &[ChatMessage]) -> Option<String> {
    let turns = recent_turns(messages);
    let lines = turns.iter().map(|(role, text)| match role {
        ChatRole::User => format!("User: {text}"),
        ChatRole::Assistant => format!("Assistant: {text}"),
    });
    (!turns.is_empty()).then(|| lines.collect::<Vec<_>>().join("\n"))
}

/// The turns of a temporary chat as a JSON list of `[role, text]`. A reply may
/// quote a line such as `User: ...`, so roles never travel inside the text.
fn temporary_history(messages: &[ChatMessage]) -> Option<String> {
    let turns = recent_turns(messages);
    let pairs = turns.iter().map(|(role, text)| match role {
        ChatRole::User => serde_json::json!(["user", text]),
        ChatRole::Assistant => serde_json::json!(["assistant", text]),
    });
    (!turns.is_empty()).then(|| serde_json::Value::Array(pairs.collect()).to_string())
}

/// The latest non-empty turns that fit the context limit, oldest first.
fn recent_turns(messages: &[ChatMessage]) -> Vec<(ChatRole, String)> {
    let mut turns = Vec::new();
    let mut used = 0usize;
    for message in messages.iter().rev() {
        let content = message.spoken.as_deref().unwrap_or(&message.content);
        if content.trim().is_empty() {
            continue;
        }
        let text = clip_preview(content, MAX_BRANCH_MESSAGE_CHARS);
        let chars = text.chars().count() + "Assistant: \n".len();
        if used + chars > MAX_BRANCH_CONTEXT_CHARS {
            break;
        }
        used += chars;
        turns.push((message.role(), text));
    }
    turns.reverse();
    turns
}

pub(crate) fn relative_time_label(timestamp_ms: i64, current_ms: i64) -> String {
    let seconds = current_ms.saturating_sub(timestamp_ms).max(0) / 1_000;
    if seconds < 60 {
        fl!("just-now")
    } else if seconds < 3_600 {
        let count: i64 = seconds / 60;
        fl!("minutes-ago", count = count)
    } else if seconds < 86_400 {
        let count: i64 = seconds / 3_600;
        fl!("hours-ago", count = count)
    } else {
        let count: i64 = seconds / 86_400;
        fl!("days-ago", count = count)
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn clip_preview(input: &str, max_chars: usize) -> String {
    let trimmed = input.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut output = trimmed.chars().take(max_chars).collect::<String>();
    output.push_str(" …");
    output
}

fn title_from_prompt(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or_default().trim();
    let mut title = first_line.chars().take(40).collect::<String>();
    if first_line.chars().count() > 40 {
        title.push('…');
    }
    if title.is_empty() {
        fl!("new-session")
    } else {
        title
    }
}

fn parse_message_segments(content: &str) -> Vec<MessageSegment> {
    let mut segments = Vec::new();
    let mut prose = String::new();
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    for line in content.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if in_code {
                segments.push(MessageSegment::Code {
                    lang: std::mem::take(&mut code_lang),
                    code: code_buf.trim_end_matches('\n').to_string(),
                });
                code_buf.clear();
                in_code = false;
            } else {
                if !prose.trim().is_empty() {
                    let items = widget::markdown::parse(&prose).collect::<Vec<_>>();
                    if !items.is_empty() {
                        segments.push(MessageSegment::Prose(items));
                    }
                }
                prose.clear();
                code_lang = rest.trim().to_string();
                in_code = true;
            }
        } else if in_code {
            code_buf.push_str(line);
            code_buf.push('\n');
        } else {
            prose.push_str(line);
            prose.push('\n');
        }
    }

    if in_code {
        segments.push(MessageSegment::Code {
            lang: code_lang,
            code: code_buf.trim_end_matches('\n').to_string(),
        });
    } else if !prose.trim().is_empty() {
        let items = widget::markdown::parse(&prose).collect::<Vec<_>>();
        if !items.is_empty() {
            segments.push(MessageSegment::Prose(items));
        }
    }
    segments
}

fn strip_inline_thoughts(input: &str) -> (String, Vec<String>) {
    const DELIMS: [(&str, &str); 3] = [
        ("[::thought", "]::"),
        ("<thought>", "</thought>"),
        ("<think>", "</think>"),
    ];
    if !DELIMS.iter().any(|&(open, _)| input.contains(open)) {
        return (input.to_string(), Vec::new());
    }
    let mut visible = String::with_capacity(input.len());
    let mut thoughts = Vec::new();
    let mut rest = input;
    while !rest.is_empty() {
        let earliest = DELIMS
            .iter()
            .filter_map(|&(open, close)| rest.find(open).map(|pos| (pos, open.len(), close)))
            .min_by_key(|&(pos, _, _)| pos);
        let Some((pos, open_len, close)) = earliest else {
            visible.push_str(rest);
            break;
        };
        visible.push_str(&rest[..pos]);
        let after_open = &rest[pos + open_len..];
        if let Some(end) = after_open.find(close) {
            let trimmed = after_open[..end].trim();
            if !trimmed.is_empty() {
                thoughts.push(trimmed.to_string());
            }
            rest = &after_open[end + close.len()..];
            if visible.is_empty() {
                rest = rest.trim_start_matches(['\r', '\n']);
            }
        } else {
            let trimmed = after_open.trim();
            if !trimmed.is_empty() {
                thoughts.push(trimmed.to_string());
            }
            break;
        }
    }
    (visible, thoughts)
}

#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/session.rs"));
}
