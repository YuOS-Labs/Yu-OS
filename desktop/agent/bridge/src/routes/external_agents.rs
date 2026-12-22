//! `/api/external-agents/*` — chat with external ACP coding agents.

use std::convert::Infallible;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use futures::stream::Stream;
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use yuos_agent_protocol::{
    ErrorCode, ExternalAgentInfo, ExternalEvent, ExternalPermissionDecision, ExternalPromptRequest,
    ExternalSelectRequest, ExternalSession, ExternalSessionCreateRequest,
    ExternalSessionUpdateRequest, validate_chat_attachments,
};

use crate::{api_error::ApiError, external_agents::Live, state::AppState};

fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest, message)
}

fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, ErrorCode::NotFound, "Unknown external agent session")
}

fn live(state: &AppState, id: &str) -> Result<std::sync::Arc<Live>, ApiError> {
    state.external.live(id).ok_or_else(not_found)
}

pub async fn agents() -> Json<Vec<ExternalAgentInfo>> {
    Json(tokio::task::spawn_blocking(crate::external_agents::agent_infos).await.unwrap_or_default())
}

pub async fn list(State(state): State<AppState>) -> Json<Vec<ExternalSession>> {
    Json(state.external.list())
}

pub async fn create(
    State(state): State<AppState>,
    Json(request): Json<ExternalSessionCreateRequest>,
) -> Result<Json<ExternalSession>, ApiError> {
    state
        .external
        .create(&request.agent, request.cwd, request.parent_id, request.title)
        .map(Json)
        .map_err(bad_request)
}

pub async fn get(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<ExternalSession>, ApiError> {
    state.external.get(&id).map(Json).ok_or_else(not_found)
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExternalSessionUpdateRequest>,
) -> Result<Json<ExternalSession>, ApiError> {
    state
        .external
        .update(&id, request.title, request.archived)
        .map(Json)
        .ok_or_else(not_found)
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    state
        .external
        .delete(&id)
        .then_some(StatusCode::NO_CONTENT)
        .ok_or_else(not_found)
}

fn event(event: &ExternalEvent) -> Event {
    Event::default()
        .event("external")
        .data(serde_json::to_string(event).unwrap_or_default())
}

/// The session's retained event log followed by live events.
pub async fn events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let live = live(&state, &id)?;
    let (log, mut receiver) = live.subscribe();
    let stream = async_stream::stream! {
        for entry in &log {
            yield Ok(event(entry));
        }
        loop {
            match receiver.recv().await {
                Ok(entry) => yield Ok(event(&entry)),
                Err(RecvError::Lagged(_)) | Err(RecvError::Closed) => break,
            }
        }
        drop(live);
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[derive(Serialize)]
pub struct Queued {
    id: String,
}

fn validate_prompt(request: &ExternalPromptRequest) -> Result<(), ApiError> {
    if request.text.trim().is_empty() && request.attachments.is_empty() {
        return Err(bad_request("Prompt is empty"));
    }
    validate_chat_attachments(&request.attachments).map_err(bad_request)
}

pub async fn prompt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExternalPromptRequest>,
) -> Result<Json<Queued>, ApiError> {
    validate_prompt(&request)?;
    let id = live(&state, &id)?.enqueue(request.text, request.attachments);
    Ok(Json(Queued { id }))
}

pub async fn status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<crate::external_agents::Status>, ApiError> {
    Ok(Json(live(&state, &id)?.status()))
}

pub async fn remove_queued(
    State(state): State<AppState>,
    Path((id, prompt_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    live(&state, &id)?.remove_queued(&prompt_id);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    live(&state, &id)?.cancel();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn permission(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExternalPermissionDecision>,
) -> Result<StatusCode, ApiError> {
    live(&state, &id)?
        .decide_permission(&request.request_id, request.option_id)
        .then_some(StatusCode::NO_CONTENT)
        .ok_or_else(|| bad_request("The permission request is no longer pending"))
}

pub async fn model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExternalSelectRequest>,
) -> Result<StatusCode, ApiError> {
    live(&state, &id)?.set_model(request.value).await.map_err(ApiError::bad_gateway)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExternalSelectRequest>,
) -> Result<StatusCode, ApiError> {
    live(&state, &id)?.set_mode(request.value).await.map_err(ApiError::bad_gateway)?;
    Ok(StatusCode::NO_CONTENT)
}
