//! Canonical conversation routes for the native Desktop Agent.

use std::collections::BTreeSet;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::DateTime;
use yuos_agent_protocol::{
    ErrorCode, HistoryMessage, HistoryResponse, SessionForkRequest, SessionRevertRequest,
    SessionSearchHit, SessionSummary, SessionUpdateRequest,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{api_error::ApiError, state::AppState, translation};
use yuosd_client::Command;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    #[serde(default)]
    archived: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangesQuery {
    #[serde(default)]
    seen: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Changes {
    cursor: String,
}

#[derive(Debug, Deserialize)]
struct ConversationList {
    conversations: Vec<Conversation>,
}

#[derive(Debug, Deserialize)]
struct ConversationResponse {
    conversation: Conversation,
}

#[derive(Debug, Deserialize)]
struct Conversation {
    id: String,
    presentation_id: String,
    title: String,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    agent_path: Option<String>,
    #[serde(default)]
    workspace_id:Option<String>,
    #[serde(default)]
    activity_id:Option<String>,
    #[serde(default)]
    messages: Vec<HistoryMessage>,
    #[serde(default)]
    message_count: u64,
    #[serde(default)]
    jobs: Vec<yuos_agent_protocol::ConversationJob>,
    #[serde(default)]
    jobs_truncated: bool,
    #[serde(default)]
    task_bindings_complete: bool,
    #[serde(default)]
    task_bindings_error: Option<String>,
    #[serde(default)]
    presentation_error: Option<String>,
}

/// Answers once a chat, Workspace or external agent session may read
/// differently than at `seen`; the cursor is `<yuosd cursor>.<external count>`.
pub async fn changes(
    State(state): State<AppState>,
    Query(query): Query<ChangesQuery>,
) -> Result<Json<Value>, ApiError> {
    let mut external = state.external.changes();
    let seen = query
        .seen
        .as_deref()
        .and_then(|seen| seen.split_once('.'))
        .filter(|(_, count)| *count == external.borrow_and_update().to_string());
    let request = state.yuosd.call(
        Command::AgentConversationChanges,
        seen.map_or_else(|| json!({}), |(cursor, _)| json!({ "seen": cursor })),
    );
    let cursor = tokio::select! {
        result = request => {
            let value = result.map_err(|error| ApiError::service_unavailable(error.to_string()))?;
            serde_json::from_value::<Changes>(value)
                .map_err(|error| ApiError::bad_gateway(format!("invalid change cursor: {error}")))?
                .cursor
        }
        Ok(()) = external.changed(), if seen.is_some() => {
            seen.map(|(cursor, _)| cursor.to_string()).unwrap_or_default()
        }
    };
    let count = *external.borrow();
    Ok(Json(json!({ "cursor": format!("{cursor}.{count}") })))
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<SessionSummary>>, ApiError> {
    let canonical = state
        .yuosd
        .call(
            Command::AgentConversationList,
            json!({ "archived": query.archived, "limit": 1_000 }),
        )
        .await
        .map_err(|error| ApiError::service_unavailable(error.to_string()))?;
    let canonical: ConversationList = serde_json::from_value(canonical)
        .map_err(|error| ApiError::bad_gateway(format!("invalid conversation list: {error}")))?;
    let mut ids = BTreeSet::new();
    let mut sessions = canonical
        .conversations
        .into_iter()
        .filter(|conversation| !conversation.deleted)
        .map(|conversation| {
            ids.insert(conversation.id.clone());
            summary(conversation, true, false)
        })
        .collect::<Result<Vec<_>, _>>()?;

    if !query.archived {
        let (archived_res, legacy_res) = tokio::join!(
            state.yuosd.call(
                Command::AgentConversationList,
                json!({ "archived": true, "limit": 1_000 }),
            ),
            state.yuosd.call(Command::MemorySessions, json!({ "limit": 1_000 })),
        );
        let archived_value =
            archived_res.map_err(|error| ApiError::service_unavailable(error.to_string()))?;
        let archived_list: ConversationList = serde_json::from_value(archived_value)
            .map_err(|error| ApiError::bad_gateway(format!("invalid archived list: {error}")))?;
        for conversation in archived_list.conversations {
            ids.insert(conversation.id);
        }
        let legacy =
            legacy_res.map_err(|error| ApiError::service_unavailable(error.to_string()))?;
        sessions.extend(
            translation::sessions(legacy)
                .map_err(ApiError::bad_gateway)?
                .into_iter()
                .filter(|session| !ids.contains(&session.id))
                .map(|mut session| {
                    session.legacy = true;
                    session.manageable = false;
                    session
                }),
        );
    }

    let running_sessions: BTreeSet<String> = state
        .yuosd
        .call(Command::TaskList, json!({ "limit": 200 }))
        .await
        .ok()
        .and_then(|val| val.get("jobs").and_then(Value::as_array).cloned())
        .into_iter()
        .flatten()
        .filter(|job| {
            matches!(
                job.get("status").and_then(Value::as_str),
                Some("running" | "pending" | "waiting_approval")
            )
        })
        .filter_map(|job| {
            job.get("session_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .collect();

    for session in &mut sessions {
        session.running = running_sessions.contains(&session.id);
    }

    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_ts_ms.unwrap_or_default()));
    Ok(Json(sessions))
}

pub async fn create(State(state):State<AppState>,Json(request):Json<yuos_agent_protocol::SessionCreateRequest>)->Result<Json<SessionSummary>,ApiError>{
    if let Some(id)=request.workspace_id.as_deref() {
        yuos_agent_protocol::workspaces::validate_id(id).map_err(|error|ApiError::new(StatusCode::BAD_REQUEST,ErrorCode::InvalidRequest,error))?;
    }
    let value=state.yuosd.call(Command::AgentConversationCreate,serde_json::to_value(&request).map_err(|error|ApiError::bad_gateway(error.to_string()))?).await
        .map_err(|error|ApiError::service_unavailable(error.to_string()))?;
    let session=summary(parse_conversation(value)?,true,false)?;
    if session.workspace_id!=request.workspace_id{return Err(ApiError::bad_gateway("Workspace conversation acknowledgement mismatch"));}
    Ok(Json(session))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionSummary>, ApiError> {
    match get_conversation(&state, &id, 1).await {
        Ok(conversation) => summary(conversation, true, false).map(Json),
        Err(primary) => {
            let value = state
                .yuosd
                .call(Command::MemorySessions, json!({ "limit": 1_000 }))
                .await
                .map_err(|_| primary)?;
            translation::sessions(value)
                .map_err(ApiError::bad_gateway)?
                .into_iter()
                .find(|session| session.id == id)
                .map(|mut session| {
                    session.legacy = true;
                    session.manageable = false;
                    Json(session)
                })
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::NOT_FOUND,
                        ErrorCode::NotFound,
                        "session not found",
                    )
                })
        }
    }
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<SessionUpdateRequest>,
) -> Result<Json<SessionSummary>, ApiError> {
    if request.title.is_none() && request.archived.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
            "conversation update requires a field",
        ));
    }
    let mut params = json!({ "id": id });
    if let Some(title) = request.title {
        params["title"] = Value::String(title);
    }
    if let Some(archived) = request.archived {
        params["archived"] = Value::Bool(archived);
    }
    let value = state
        .yuosd
        .call(Command::AgentConversationUpdate, params)
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    parse_conversation(value)
        .and_then(|conversation| summary(conversation, true, false))
        .map(Json)
}

/// Fork, then rewind the fork by `drop_user_turns`: the broker fork keeps a
/// leading turn count, while the desktop knows only turns from the end.
pub async fn fork(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Option<Json<SessionForkRequest>>,
) -> Result<Json<SessionSummary>, ApiError> {
    let drop_user_turns = request.map_or(0, |Json(request)| request.drop_user_turns);
    let value = state
        .yuosd
        .call(Command::AgentConversationFork, json!({ "id": id }))
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    let mut conversation = parse_conversation(value)?;
    if drop_user_turns > 0 {
        conversation = revert_conversation(&state, &conversation.id, drop_user_turns).await?;
    }
    summary(conversation, true, false).map(Json)
}

pub async fn revert(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<SessionRevertRequest>,
) -> Result<Json<SessionSummary>, ApiError> {
    if request.user_turns == 0 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
            "conversation revert requires at least one user turn",
        ));
    }
    let conversation = revert_conversation(&state, &id, request.user_turns).await?;
    summary(conversation, true, false).map(Json)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchQuery {
    q: String,
}

#[derive(Debug, Deserialize)]
struct SearchResults {
    results: Vec<SessionSearchHit>,
}

/// Content search across the listed (non-archived) conversations.
pub async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Vec<SessionSearchHit>>, ApiError> {
    let value = state
        .yuosd
        .call(
            Command::AgentConversationSearch,
            json!({ "query": query.q, "limit": 1_000 }),
        )
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    let results: SearchResults = serde_json::from_value(value)
        .map_err(|error| ApiError::bad_gateway(format!("invalid conversation search: {error}")))?;
    Ok(Json(results.results))
}

async fn revert_conversation(
    state: &AppState,
    id: &str,
    user_turns: u32,
) -> Result<Conversation, ApiError> {
    let value = state
        .yuosd
        .call(
            Command::AgentConversationRevert,
            json!({ "id": id, "user_turns": user_turns }),
        )
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    parse_conversation(value)
}

pub async fn delete_one(
    State(_state): State<AppState>,
    Path(_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    Err(ApiError::new(
        StatusCode::NOT_IMPLEMENTED,
        ErrorCode::NotImplemented,
        "conversation deletion is not implemented",
    ))
}

pub async fn history(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<HistoryResponse>, ApiError> {
    match get_conversation(&state, &id, 500).await {
        Ok(conversation) => {
            let mut messages = conversation.messages;
            let mut jobs = conversation.jobs;
            translation::sanitize_history_messages(&mut messages);
            translation::sanitize_task_presentations(&mut jobs);
            Ok(Json(HistoryResponse {
                session_id: conversation.id,
                workspace_id:conversation.workspace_id,
                n: messages.len(),
                messages,
                jobs,
                jobs_truncated: conversation.jobs_truncated,
                task_bindings_complete: conversation.task_bindings_complete,
                task_bindings_error: conversation.task_bindings_error,
                presentation_error: conversation.presentation_error,
            }))
        }
        Err(primary) => {
            let value = state
                .yuosd
                .call(
                    Command::MemoryHistory,
                    json!({ "session_id": id, "limit": 500 }),
                )
                .await
                .map_err(|_| primary)?;
            translation::history(value)
                .map(Json)
                .map_err(ApiError::bad_gateway)
        }
    }
}

async fn get_conversation(
    state: &AppState,
    id: &str,
    limit: u32,
) -> Result<Conversation, ApiError> {
    let value = state
        .yuosd
        .call(
            Command::AgentConversationGet,
            json!({ "id": id, "limit": limit }),
        )
        .await
        .map_err(|error| ApiError::bad_gateway(error.to_string()))?;
    parse_conversation(value)
}

fn parse_conversation(value: Value) -> Result<Conversation, ApiError> {
    serde_json::from_value::<ConversationResponse>(value)
        .map(|response| response.conversation)
        .map_err(|error| ApiError::bad_gateway(format!("invalid conversation: {error}")))
}

fn summary(
    conversation: Conversation,
    manageable: bool,
    legacy: bool,
) -> Result<SessionSummary, ApiError> {
    let message_count = i64::try_from(conversation.message_count)
        .map_err(|_| ApiError::bad_gateway("conversation message count is too large"))?;
    let last_ts_ms = DateTime::parse_from_rfc3339(&conversation.updated_at)
        .map_err(|error| ApiError::bad_gateway(format!("invalid conversation timestamp: {error}")))?
        .timestamp_millis();
    Ok(SessionSummary {
        id: conversation.id,
        presentation_id: Some(conversation.presentation_id),
        title: conversation.title,
        created_at: Some(conversation.created_at),
        updated_at: Some(conversation.updated_at),
        last_ts_ms: Some(last_ts_ms),
        message_count,
        archived: conversation.archived,
        manageable,
        legacy,
        running: false,
        parent_id: conversation.parent_id,
        agent_path: conversation.agent_path,
        workspace_id:conversation.workspace_id,
        activity_id:conversation.activity_id,
    })
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/routes/sessions.rs"
    ));
}
