//! External ACP agent sessions (Copilot, Claude Code, Codex, ...) served by
//! the bridge. The bridge streams each session's event log; this module turns
//! it into ordinary transcript messages so the chat view renders it unchanged.

use std::hash::{Hash, Hasher};
use std::time::Duration;

use anyhow::{Context, Result};
use cosmic::iced::Subscription;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use yuos_agent_protocol::{
    BridgeEndpoint, ChatAttachment, ExternalAgentInfo, ExternalChoice, ExternalEvent,
    ExternalPrompt, ExternalSession, ToolCallView, ToolPhase,
    ToolResultView,
};

use crate::bridge::{bridge_url, response_error, validate_response_protocol, versioned_request};
use crate::bridge_state::BridgeState;
use crate::fl;
use crate::presented;
use crate::session::{ChatMessage, ChatRole, LocalSession, SessionState};

pub(crate) mod approval;
pub(crate) use approval::PendingPermission;

#[derive(serde::Deserialize)]
struct Changes {
    cursor: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ExternalState {
    pub(crate) id: String,
    pub(crate) agent: String,
    pub(crate) agent_name: String,
    pub(crate) cwd: String,
    pub(crate) ready: bool,
    pub(crate) permissions: Vec<PendingPermission>,
    unconfirmed: Vec<approval::Unconfirmed>,
    /// When permission cards last moved.
    shifted: Option<std::time::Instant>,
    /// What became of a permission request that has no card any more.
    pub(crate) notice: Option<String>,
    pub(crate) queue: Vec<ExternalPrompt>,
    pub(crate) models: Vec<ExternalChoice>,
    pub(crate) model: Option<String>,
    pub(crate) modes: Vec<ExternalChoice>,
    pub(crate) mode: Option<String>,
    pub(crate) usage: Option<(u64, u64)>,
    plans: usize,
}

impl ExternalState {
    pub(crate) fn from_session(session: &ExternalSession) -> Self {
        Self {
            id: session.id.clone(),
            agent: session.agent.clone(),
            agent_name: session.agent_name.clone(),
            cwd: session.cwd.clone(),
            ..Self::default()
        }
    }
}

/// The assistant message to extend. `after_text` starts a new one when the
/// current one already shows text, keeping tools and thoughts in order.
fn assistant_block(session: &mut LocalSession, after_text: bool) -> &mut ChatMessage {
    if session.messages.last().is_none_or(|message| {
        message.role() != ChatRole::Assistant || (after_text && !message.content.trim().is_empty())
    }) {
        if let Some(previous) = session.messages.last_mut() {
            previous.in_progress = false;
        }
        session.messages.push(ChatMessage::assistant_streaming());
    }
    let running = session.running;
    let message = session.messages.last_mut().expect("assistant message");
    message.in_progress = running;
    message
}

fn assistant(session: &mut LocalSession) -> &mut ChatMessage {
    assistant_block(session, false)
}

fn phase(status: &str) -> ToolPhase {
    match status {
        "completed" => ToolPhase::Completed,
        "failed" => ToolPhase::Failed,
        "in_progress" => ToolPhase::Running,
        _ => ToolPhase::Preparing,
    }
}

/// Apply one bridge event to the session's transcript and controls.
pub(crate) fn apply(session: &mut LocalSession, event: ExternalEvent) {
    if session.external.is_none() {
        return;
    }
    fn state(session: &mut LocalSession) -> &mut ExternalState {
        session.external.as_mut().expect("external session")
    }
    match event {
        ExternalEvent::Reset => {
            let state = state(session);
            let mut fresh = ExternalState {
                id: state.id.clone(),
                agent: state.agent.clone(),
                agent_name: state.agent_name.clone(),
                cwd: state.cwd.clone(),
                ..ExternalState::default()
            };
            state.carry_approvals(&mut fresh);
            *state = fresh;
            session.messages.clear();
            session.running = false;
        }
        ExternalEvent::Status { running, ready } => {
            state(session).ready = ready;
            session.running = running;
            if !running {
                for message in &mut session.messages {
                    message.in_progress = false;
                }
            }
        }
        ExternalEvent::UserMessage { text, images } => {
            let mut message = ChatMessage::user(text);
            if images > 0 {
                message.content.push_str("\n\n");
                message.content.push_str(&fl!("external-images", count = images));
            }
            session.messages.push(message);
        }
        ExternalEvent::UserChunk { text } => match session.messages.last_mut() {
            Some(message) if message.role() == ChatRole::User => message.content.push_str(&text),
            _ => session.messages.push(ChatMessage::user(text)),
        },
        ExternalEvent::MessageChunk { text } => {
            let message = assistant(session);
            message.content.push_str(&text);
            message.refresh_markdown();
        }
        ExternalEvent::ThoughtChunk { text } => {
            let message = assistant_block(session, true);
            match message.reasoning.last_mut() {
                Some(last) if message.content.is_empty() => last.push_str(&text),
                _ => message.reasoning.push(text),
            }
        }
        ExternalEvent::ToolCall { id, title, kind: _, status, input } => {
            let call = ToolCallView {
                id: id.clone(),
                name: title,
                input,
                partial_json: String::new(),
                in_progress: false,
                phase: Some(phase(&status)),
            };
            match session
                .messages
                .iter_mut()
                .rev()
                .find(|message| message.tool_calls.iter().any(|existing| existing.id == id))
            {
                Some(message) => message.upsert_tool_call(call),
                None => assistant_block(session, true).upsert_tool_call(call),
            }
        }
        ExternalEvent::ToolCallUpdate { id, title, status, output } => {
            let message = session
                .messages
                .iter_mut()
                .rev()
                .find(|message| message.tool_calls.iter().any(|call| call.id == id));
            let Some(message) = message else {
                return;
            };
            let call = message.tool_calls.iter_mut().find(|call| call.id == id).expect("tool call");
            if let Some(title) = title {
                call.name = title;
            }
            if let Some(status) = &status {
                call.phase = Some(phase(status));
            }
            let name = call.name.clone();
            if matches!(status.as_deref(), Some("completed" | "failed")) || output.is_some() {
                message.upsert_tool_result(ToolResultView {
                    id,
                    name,
                    text: output.unwrap_or_default(),
                    is_error: status.as_deref() == Some("failed"),
                    ..ToolResultView::default()
                });
            }
        }
        ExternalEvent::Plan { entries } => {
            state(session).plans += 1;
            let id = format!("plan-{}", state(session).plans);
            let items: Vec<Value> = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    json!({"id": index.to_string(), "title": entry.content, "status": entry.status})
                })
                .collect();
            assistant_block(session, true).tool_calls.push(ToolCallView {
                id,
                name: presented::TODO.to_string(),
                input: json!({"command": "write", "items": items}),
                partial_json: String::new(),
                in_progress: false,
                phase: Some(ToolPhase::Completed),
            });
        }
        ExternalEvent::PermissionRequest(request) => state(session).request_permission(request),
        ExternalEvent::PermissionResolved { request_id } => state(session).permission_resolved(&request_id),
        ExternalEvent::Queue { prompts } => state(session).queue = prompts,
        ExternalEvent::Models { available, current } => {
            let state = state(session);
            state.models = available;
            state.model = current;
        }
        ExternalEvent::Modes { available, current } => {
            let state = state(session);
            state.modes = available;
            state.mode = current;
        }
        ExternalEvent::Usage { used, size } => state(session).usage = Some((used, size)),
        ExternalEvent::TurnEnded { stop_reason } => {
            let message = assistant(session);
            message.in_progress = false;
            match stop_reason.as_str() {
                "max_tokens" => message.warnings.push(fl!("external-output-limit")),
                "max_turn_requests" => message.warnings.push(fl!("external-turn-limit")),
                "refusal" => message.warnings.push(fl!("external-refusal")),
                _ => {}
            }
        }
        ExternalEvent::Error { message: error } => {
            let message = assistant(session);
            message.in_progress = false;
            message.error = Some(error);
        }
    }
    session.message_count = session.messages.len() as i64;
}

/// Whether `id` names an external session rather than a Yu conversation.
pub(crate) fn is_session_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

// ------------------------------------------------------------------ HTTP

async fn call<T: DeserializeOwned>(
    endpoint: BridgeEndpoint,
    method: reqwest::Method,
    path: String,
    body: Option<Value>,
) -> Result<T> {
    let url = bridge_url(&endpoint, &path);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .with_context(|| fl!("bridge-client-failed"))?;
    let (mut request, selected) = versioned_request(client.request(method.clone(), &url), &endpoint)?;
    request = request.bearer_auth(&endpoint.token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.with_context(|| format!("{method} {url}"))?;
    validate_response_protocol(&response, selected)?;
    if !response.status().is_success() {
        return Err(response_error(response, &url).await);
    }
    let bytes = response.bytes().await.with_context(|| fl!("bridge-decode-failed"))?;
    let bytes = if bytes.is_empty() { b"null".as_slice() } else { &bytes };
    serde_json::from_slice(bytes).with_context(|| fl!("bridge-decode-failed"))
}

pub(crate) async fn list_agents(endpoint: BridgeEndpoint) -> Result<Vec<ExternalAgentInfo>> {
    call(endpoint, reqwest::Method::GET, "/api/external-agents".into(), None).await
}

pub(crate) async fn list_sessions(endpoint: BridgeEndpoint) -> Result<Vec<ExternalSession>> {
    call(endpoint, reqwest::Method::GET, "/api/external-agents/sessions".into(), None).await
}

/// Emits when a chat, Workspace or external session list may read differently,
/// and every few seconds while the bridge does not answer.
pub(crate) fn list_changes(endpoint: BridgeEndpoint) -> Subscription<()> {
    let key = StreamKey { id: "list-changes".into(), endpoint };
    Subscription::run_with(key, |key| {
        let endpoint = key.endpoint.clone();
        async_stream::stream! {
            let mut seen = String::new();
            loop {
                let path = format!("/api/sessions/changes?seen={seen}");
                let pause = match call::<Changes>(endpoint.clone(), reqwest::Method::GET, path, None).await {
                    Ok(Changes { cursor }) if cursor == seen => continue,
                    Ok(Changes { cursor }) => {
                        seen = cursor;
                        2
                    }
                    Err(_) => 4,
                };
                yield ();
                tokio::time::sleep(Duration::from_secs(pause)).await;
            }
        }
    })
}

pub(crate) async fn create_session(endpoint: BridgeEndpoint, agent: String) -> Result<ExternalSession> {
    call(
        endpoint,
        reqwest::Method::POST,
        "/api/external-agents/sessions".into(),
        Some(json!({"agent": agent})),
    )
    .await
}

pub(crate) async fn update_session(
    endpoint: BridgeEndpoint,
    id: String,
    title: Option<String>,
    archived: Option<bool>,
) -> Result<ExternalSession> {
    call(
        endpoint,
        reqwest::Method::PATCH,
        format!("/api/external-agents/sessions/{id}"),
        Some(json!({"title": title, "archived": archived})),
    )
    .await
}

pub(crate) async fn prompt(
    endpoint: BridgeEndpoint,
    id: String,
    text: String,
    attachments: Vec<ChatAttachment>,
) -> Result<()> {
    call::<Value>(
        endpoint,
        reqwest::Method::POST,
        format!("/api/external-agents/sessions/{id}/prompt"),
        Some(json!({"text": text, "attachments": attachments})),
    )
    .await
    .map(|_| ())
}

/// The answer to one permission request; no option declines it. Anything but a
/// refusal names the digest of the operation that the user saw.
pub(crate) fn permission_decision(
    request_id: &str,
    option_id: Option<&str>,
    operation_sha256: Option<&str>,
) -> Value {
    let mut decision = json!({"request_id": request_id, "option_id": option_id});
    if let Some(sha256) = operation_sha256 {
        decision["operation_sha256"] = sha256.into();
    }
    decision
}

/// `action` is a session sub-path such as `cancel` or `queue/<id>`.
pub(crate) async fn act(
    endpoint: BridgeEndpoint,
    method: reqwest::Method,
    id: String,
    action: String,
    body: Option<Value>,
) -> Result<()> {
    call::<Value>(endpoint, method, format!("/api/external-agents/sessions/{id}/{action}"), body)
        .await
        .map(|_| ())
}

// ---------------------------------------------------------- subscription

#[derive(Clone)]
struct StreamKey {
    id: String,
    endpoint: BridgeEndpoint,
}

impl Hash for StreamKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.endpoint.port.hash(state);
        self.endpoint.token.hash(state);
    }
}

/// The pause before the stream is opened again.
#[cfg(not(test))]
const REOPEN: Duration = Duration::from_secs(2);
#[cfg(test)]
const REOPEN: Duration = Duration::from_millis(50);
/// Tries between two reports of the same failure, about 30 seconds.
const REPORT_EVERY: u32 = 15;

/// What the event stream of one session at one endpoint reports.
#[derive(Debug, Clone)]
pub struct StreamUpdate {
    pub(crate) endpoint: BridgeEndpoint,
    pub(crate) session: String,
    pub(crate) change: StreamChange,
}

#[derive(Debug, Clone)]
pub(crate) enum StreamChange {
    Event(ExternalEvent),
    /// Events may be missing until the stream opens again. `offline` if the
    /// bridge no longer answers at this endpoint, not if a stream just ended or
    /// the bridge refused this session.
    Interrupted { offline: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Received {
    Nothing,
    /// The session shows something new.
    Changed,
    /// Look for the bridge again.
    BridgeLost,
}

/// Apply `update` unless it comes from an endpoint that is no longer in use.
pub(crate) fn receive(bridge: &mut BridgeState, sessions: &mut SessionState, update: StreamUpdate) -> Received {
    if bridge.endpoint() != Some(&update.endpoint) {
        return Received::Nothing;
    }
    match update.change {
        StreamChange::Event(event) => {
            if sessions.apply_external(&update.session, event) { Received::Changed } else { Received::Nothing }
        }
        StreamChange::Interrupted { offline } => {
            if let Some(external) = sessions.external_mut(&update.session) {
                external.recheck_permissions();
            }
            if offline && begin_reconnect(bridge, &update.endpoint) { Received::BridgeLost } else { Received::Nothing }
        }
    }
}

/// Start looking for the bridge again because `used` did not answer. A late
/// failure of an earlier endpoint says nothing about the current one.
fn begin_reconnect(bridge: &mut BridgeState, used: &BridgeEndpoint) -> bool {
    bridge.endpoint() == Some(used) && bridge.begin_connect()
}

/// Live events of one session; reconnects and replays after drops.
pub(crate) fn subscription(endpoint: BridgeEndpoint, id: String) -> Subscription<StreamUpdate> {
    Subscription::run_with(StreamKey { id, endpoint }, |key| events(key.endpoint.clone(), key.id.clone()))
}

pub(crate) fn events(endpoint: BridgeEndpoint, session: String) -> impl futures::Stream<Item = StreamUpdate> {
    async_stream::stream! {
        let update = |change| StreamUpdate { endpoint: endpoint.clone(), session: session.clone(), change };
        let mut failed: Option<(bool, u32)> = None;
        loop {
            match open(&endpoint, &session).await {
                Ok(response) => {
                    failed = None;
                    yield update(StreamChange::Event(ExternalEvent::Reset));
                    let mut bytes = response.bytes_stream();
                    let mut buffer = Vec::new();
                    while let Some(Ok(chunk)) = bytes.next().await {
                        buffer.extend_from_slice(&chunk);
                        while let Some(end) = buffer.windows(2).position(|window| window == b"\n\n") {
                            let block: Vec<u8> = buffer.drain(..end + 2).collect();
                            let block = String::from_utf8_lossy(&block);
                            let data: String = block
                                .lines()
                                .filter_map(|line| line.strip_prefix("data:"))
                                .map(str::trim_start)
                                .collect();
                            if let Ok(event) = serde_json::from_str::<ExternalEvent>(&data) {
                                yield update(StreamChange::Event(event));
                            }
                        }
                    }
                    // Whether the bridge is gone shows when the stream opens again.
                    yield update(StreamChange::Interrupted { offline: false });
                }
                Err(offline) => {
                    let tries = match failed {
                        Some((before, tries)) if before == offline => tries + 1,
                        _ => 0,
                    };
                    failed = Some((offline, tries));
                    if tries % REPORT_EVERY == 0 {
                        yield update(StreamChange::Interrupted { offline });
                    }
                }
            }
            tokio::time::sleep(REOPEN).await;
        }
    }
}

/// Open the event stream; the error says whether the bridge is not at `endpoint`.
async fn open(endpoint: &BridgeEndpoint, session: &str) -> Result<reqwest::Response, bool> {
    let url = bridge_url(endpoint, &format!("/api/external-agents/sessions/{session}/events"));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| false)?;
    let (request, selected) = versioned_request(client.get(&url), endpoint).map_err(|_| true)?;
    let response = request
        .bearer_auth(&endpoint.token)
        .header("Accept", "text/event-stream")
        .send()
        .await
        .map_err(|_| true)?;
    validate_response_protocol(&response, selected).map_err(|_| true)?;
    match response.status() {
        status if status.is_success() => Ok(response),
        // A restarted bridge has a new token.
        status => Err(status == reqwest::StatusCode::UNAUTHORIZED),
    }
}
