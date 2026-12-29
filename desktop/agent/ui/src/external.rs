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
    ExternalPermissionOption, ExternalPrompt, ExternalSession, ToolCallView, ToolPhase,
    ToolResultView,
};

use crate::bridge::{bridge_url, response_error, validate_response_protocol, versioned_request};
use crate::fl;
use crate::presented;
use crate::session::{ChatMessage, ChatRole, LocalSession};

#[derive(serde::Deserialize)]
struct Changes {
    cursor: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingPermission {
    pub(crate) request_id: String,
    pub(crate) title: String,
    /// The agent's own refusals; it may offer none.
    pub(crate) options: Vec<ExternalPermissionOption>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ExternalState {
    pub(crate) id: String,
    pub(crate) agent: String,
    pub(crate) agent_name: String,
    pub(crate) cwd: String,
    pub(crate) ready: bool,
    pub(crate) permissions: Vec<PendingPermission>,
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
            let fresh = ExternalState {
                id: state.id.clone(),
                agent: state.agent.clone(),
                agent_name: state.agent_name.clone(),
                cwd: state.cwd.clone(),
                ..ExternalState::default()
            };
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
        ExternalEvent::PermissionRequest(request) => {
            // The card shows only the title, so the user has not reviewed the
            // operation and may not allow it from here.
            let permission = PendingPermission {
                request_id: request.request_id,
                title: request.title,
                options: request.options.into_iter().filter(|option| option.kind.starts_with("reject")).collect(),
            };
            let permissions = &mut state(session).permissions;
            match permissions.iter_mut().find(|existing| existing.request_id == permission.request_id) {
                Some(existing) => *existing = permission,
                None => permissions.push(permission),
            }
        }
        ExternalEvent::PermissionResolved { request_id } => {
            state(session).permissions.retain(|permission| permission.request_id != request_id);
        }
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

/// The answer to one permission request; no option declines it.
pub(crate) fn permission_decision(request_id: &str, option_id: Option<&str>) -> Value {
    json!({"request_id": request_id, "option_id": option_id})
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

/// Live events of one session; reconnects and replays after drops.
pub(crate) fn subscription(endpoint: BridgeEndpoint, id: String) -> Subscription<(String, ExternalEvent)> {
    Subscription::run_with(StreamKey { id, endpoint }, |key| events(key.clone()))
}

fn events(key: StreamKey) -> impl futures::Stream<Item = (String, ExternalEvent)> {
    async_stream::stream! {
        loop {
            if let Ok(response) = open(&key).await {
                yield (key.id.clone(), ExternalEvent::Reset);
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
                            yield (key.id.clone(), event);
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

async fn open(key: &StreamKey) -> Result<reqwest::Response> {
    let url = bridge_url(&key.endpoint, &format!("/api/external-agents/sessions/{}/events", key.id));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let (request, selected) = versioned_request(client.get(&url), &key.endpoint)?;
    let response = request
        .bearer_auth(&key.endpoint.token)
        .header("Accept", "text/event-stream")
        .send()
        .await?;
    validate_response_protocol(&response, selected)?;
    if !response.status().is_success() {
        return Err(response_error(response, &url).await);
    }
    Ok(response)
}
